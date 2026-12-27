//! Vim mode in code views (WORKSP-12): with the `vim` setting on, a code view is in normal
//! mode, where keys move the cursor, until a key enters insert mode.

use detente_core::files;
use detente_core::git::Repo;
use detente_core::line_shift::LineShift;
use detente_core::navigate::Location;
use detente_core::vim::{self, Motion, Operator};
use gpui::base::input::RopeExt;
use gpui::component::Sizable;
use gpui::component::input::{
    Backspace, DeleteToBeginningOfLine, DeleteToPreviousWordStart, EditorState, Escape,
    GoToDefinition, Input, InputEvent, InputState, Position, Rope, ShowHover,
};
use gpui::{Action, App, Context, Entity, KeyBinding, Window, actions, prelude::*};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use crate::code::CodeView;

mod typed;
pub use typed::{Offered, SetMarkOf, Shared};

/// [`vim::visual_range`], read from the rope: it runs on every frame of a visual mode.
pub(crate) fn visual_range(
    rope: &Rope,
    anchor: usize,
    head: usize,
    line: bool,
) -> std::ops::Range<usize> {
    let first = anchor.min(head).min(rope.len());
    let last = anchor.max(head).min(rope.len());
    if line {
        let start = rope.line_start_offset(rope.offset_to_point(first).row);
        let next = rope.offset_to_point(last).row + 1;
        let end = match next < rope.lines_len() {
            true => rope.line_start_offset(next),
            false => rope.len(),
        };
        return start..end;
    }
    first..last + rope.char_at(last).map_or(0, char::len_utf8)
}

/// The key context of a code view in normal mode, beside [`crate::CODE_CONTEXT`].
pub const NORMAL_CONTEXT: &str = "VimNormal";
/// The editor of a code view in normal mode: for keys the editor binds itself.
const NORMAL_EDITOR_CONTEXT: &str = "VimNormal > Input";
/// The key context a code view has in all of vim's modes, its boxes included.
pub const FILE_CONTEXT: &str = "VimFile";
/// The key context a code view has beside [`NORMAL_CONTEXT`] in the visual modes.
pub const VISUAL_CONTEXT: &str = "VimVisual";
/// The key context a diff view has beside [`crate::DIFF_CONTEXT`] in vim mode, while it has
/// the focus itself (not a box in it being typed in).
pub const DIFF_CONTEXT: &str = "VimDiff";
/// The context of the file tree with vim mode on.
pub const TREE_CONTEXT: &str = "VimTree";
/// The context of the pull request and issue list with vim mode on, while it has the focus
/// itself (not a box in it being typed in).
pub const LIST_CONTEXT: &str = "VimList";
/// The context of the conflict view with vim mode on.
pub const CONFLICTS_CONTEXT: &str = "VimConflicts";
/// The key context of a code view while a command waits for a mark's letter. No letter is bound
/// in it, so the letter reaches the view as a key.
pub const PENDING_CONTEXT: &str = "VimPending";
/// The editor of a code view while a command waits for a letter.
const PENDING_EDITOR_CONTEXT: &str = "VimPending > Input";
/// The key context of a code view while a search is being typed.
pub const SEARCH_CONTEXT: &str = "VimSearch";
/// Key context of a code view while a list of places over it has the keys.
pub const PICKER_CONTEXT: &str = "VimPicker";
/// The box a search, an ex command, a line, or a new name is typed in.
const SEARCH_BOX_CONTEXT: &str = "VimSearch > Input";
/// The key context of a code view in insert mode.
pub const INSERT_CONTEXT: &str = "VimInsert";
/// The key context a code view has beside [`NORMAL_CONTEXT`] while an operator waits for its
/// motion or text object.
pub const OPERATOR_CONTEXT: &str = "VimOperator";
/// The key context a code view has beside [`OPERATOR_CONTEXT`] while the operator is `gc`.
pub const COMMENT_CONTEXT: &str = "VimComment";
/// The editor of a code view in insert mode: for keys the editor binds itself.
const INSERT_EDITOR_CONTEXT: &str = "VimInsert > Input";
/// Replace mode (`R`), which is insert mode where typing replaces characters.
const REPLACE_CONTEXT: &str = "VimReplace";
/// The editor's own context in replace mode.
const REPLACE_EDITOR_CONTEXT: &str = "VimReplace > Input";
/// The window with vim mode on, whatever has the focus.
pub const VIM_CONTEXT: &str = "Vim";
/// A box that text is typed in with vim mode on, which a code view in normal mode is not.
const TEXT_CONTEXT: &str = "Vim > Input && !VimNormal";
/// Where `ctrl-w` starts a window command: normal mode, and all that is not text.
const WINDOW_CONTEXT: &str = "VimNormal || VimDiff || Vim && !Input";
/// Normal mode outside the visual modes.
const NOT_VISUAL: &str = "VimNormal && !VimVisual";
/// Normal mode with no operator waiting, outside the visual modes.
const PLAIN_NORMAL: &str = "VimNormal && !VimVisual && !VimOperator";
/// Normal mode or a visual one, with no operator waiting.
const NO_OPERATOR: &str = "VimNormal && !VimOperator";

/// Whether letters are vim's commands where the focus is, not text.
pub(crate) fn commands(window: &Window) -> bool {
    let is = |context: &gpui::KeyContext| {
        [NORMAL_CONTEXT, VISUAL_CONTEXT]
            .iter()
            .any(|vim| context.contains(vim))
    };
    window.context_stack().iter().any(is)
}

actions!(
    vim,
    [
        /// Move left in the line (`h`).
        Left,
        /// Move down a line (`j`).
        Down,
        /// Move up a line (`k`).
        Up,
        /// Move right in the line (`l`).
        Right,
        /// Move to the next word's start (`w`).
        NextWord,
        /// Move to the previous word's start (`b`).
        PreviousWord,
        /// Move to the word's end (`e`).
        WordEnd,
        /// Move to the line's start, or add a 0 to the count (`0`).
        LineStart,
        /// Move to the line's first character that is not blank (`^`).
        FirstNonBlank,
        /// Move to the line's end (`$`).
        LineEnd,
        /// Move to the first line, or the count's (`gg`).
        FileStart,
        /// Move to the last line, or the count's (`G`).
        FileEnd,
        /// Move to the next empty line (`}`).
        ParagraphForward,
        /// Move to the previous empty line (`{`).
        ParagraphBack,
        /// Move to the matching bracket (`%`).
        MatchingBracket,
        /// Move to the next sentence's start (`)`).
        SentenceForward,
        /// Move to the sentence's start, or the one before's (`(`).
        SentenceBack,
        /// Move to the first character that is not blank of the line below (`+`).
        LineBelow,
        /// Move to the first character that is not blank of the line above (`-`).
        LineAbove,
        /// Move to the line's first character that is not blank, the count less one lines down
        /// (`_`).
        LineOn,
        /// Move to the line's first character, or the count's (`|`).
        Column,
        /// Scroll down half the lines in view, or the count, the cursor with them (`ctrl-d`).
        HalfPageDown,
        /// Scroll up half the lines in view, or the count, the cursor with them (`ctrl-u`).
        HalfPageUp,
        /// Scroll the view down a line, or the count's, keeping the cursor unless it would
        /// leave the view (`ctrl-e`).
        ScrollDown,
        /// Scroll the view up a line, or the count's, the same way (`ctrl-y`).
        ScrollUp,
        /// Scroll down a page, or the count's (`ctrl-f`).
        PageForward,
        /// Scroll up a page, or the count's (`ctrl-b`).
        PageBack,
        /// Wait for a window command: `h j k l w W v s c q` or an arrow after
        /// `ctrl-w`. On its own, nothing,
        /// so it never closes the tab (`ctrl-w`).
        WindowCommand,
        /// Type a search for the text after the cursor (`/`).
        SearchForward,
        /// Type a search for the text before the cursor (`?`).
        SearchBackward,
        /// Repeat the search (`n`).
        SearchNext,
        /// Repeat the search the other way (`N`).
        SearchPrevious,
        /// Search for the word at the cursor (`*`).
        SearchWord,
        /// Search backward for the word at the cursor (`#`).
        SearchWordBackward,
        /// Search for the word at the cursor, also inside other words (`g*`).
        SearchText,
        /// Search backward for the word at the cursor, also inside other words (`g#`).
        SearchTextBackward,
        /// Select the last search's match at or after the cursor, for the operator waiting if one
        /// is; in a visual mode, select to the end of the next one (`gn`).
        SelectMatch,
        /// Select the last search's match at or before the cursor, as `gn` does (`gN`).
        SelectMatchBack,
        /// Go to the place of an older change, or the count's older (`g;`).
        OlderChange,
        /// Go to the place of a newer change, after `g;` (`g,`).
        NewerChange,
        /// Enter insert mode where it was last left (`gi`).
        InsertAgain,
        /// Repeat the last `:s` on the cursor's line, without its flags (`&`).
        RepeatSubstitute,
        /// Repeat the last `:s` on every line, with its flags (`g&`).
        RepeatSubstituteEverywhere,
        /// Set the mark of the letter typed next at the cursor (`m`).
        SetMark,
        /// Go to the line of the mark of the letter typed next (`'`).
        GoToMarkLine,
        /// Go to the mark of the letter typed next (`` ` ``).
        GoToMark,
        /// Select from the cursor as it moves, or stop selecting (`v`).
        Visual,
        /// Select whole lines from the cursor's as it moves, or stop selecting (`V`).
        VisualLine,
        /// Enter block visual mode, or leave it (`ctrl-v`).
        VisualBlock,
        /// Insert before the block on each of its lines (`I` in block visual mode).
        BlockInsertStart,
        /// Append after the block on each of its lines (`A` in block visual mode).
        BlockAppend,
        /// Swap the selection's ends, moving the cursor to the other one (`o` in a visual
        /// mode).
        SwapEnds,
        /// Copy the cursor's line, or in a visual mode the lines selected, to the clipboard (`Y`).
        YankLines,
        /// Copy the selection, or the cursor's line, to the clipboard (`y` in a visual mode,
        /// `yy` otherwise).
        Yank,
        /// Put the register's text after the cursor, or below its line for whole lines, as many
        /// times as the count; in a visual mode it replaces the selection (`p`).
        PutAfter,
        /// Put the register's text at the cursor, or above its line for whole lines (`P`).
        PutBefore,
        /// Put like `p`, with the cursor just after the text put (`gp`).
        PutAfterMoving,
        /// Put like `P`, with the cursor just after the text put (`gP`).
        PutBeforeMoving,
        /// Add the count, or 1, to the number at or after the cursor in its line, or to the
        /// first number of each line selected (`ctrl-a`).
        Increment,
        /// Take the count, or 1, from the number, as `ctrl-a` finds it (`ctrl-x`).
        Decrement,
        /// Use the register of the letter typed next for the next yank, delete, change, or put
        /// (`"`).
        UseRegister,
        /// Delete over the motion typed next, the selection in a visual mode, or with a
        /// second `d` the cursor's line and the count's lines after it (`d`).
        Delete,
        /// Delete like `d`, then enter insert mode (`c`).
        Change,
        /// Copy over the motion typed next, or with a second `y` the cursor's line and the
        /// count's lines after it (`y`).
        YankOperator,
        /// Indent the lines the motion typed next covers, or the selection's, by one level
        /// (`>`; `>>` the cursor's line).
        Indent,
        /// Take one level of indentation from the lines, as `>` covers them (`<`).
        Outdent,
        /// Lowercase over the motion typed next, or the selection (`gu`, `u` in a visual mode).
        Lowercase,
        /// Uppercase over the motion typed next, or the selection (`gU`, `U` in a visual mode).
        Uppercase,
        /// Swap the case over the motion typed next, or the selection (`g~`, `~` in a visual
        /// mode).
        ToggleCase,
        /// Comment out the lines over the motion typed next, or the selection's, or comment
        /// them back in (`gc`).
        Comment,
        /// Comment out the cursor's line and the count's after it, or back in (`gcc`).
        CommentLines,
        /// Indent the lines over the motion typed next, or the selection's, from the line
        /// above and their brackets (`=`).
        Reindent,
        /// Record the keys typed next in the register typed next, until `q` again (`q`).
        RecordMacro,
        /// Type the keys recorded in the register typed next, or the count's times (`@`; `@@`
        /// for the last one played).
        PlayMacro,
        /// Swap the case of the cursor's character, and the count's after it, moving past
        /// them (`~`).
        ToggleCaseHere,
        /// The word, run of punctuation, or blanks at the cursor, for the operator waiting or
        /// the visual mode (`iw`).
        InnerWord,
        /// The word with the blanks after it, else before it (`aw`).
        AroundWord,
        /// The run of characters that are not blank, or blanks, at the cursor (`iW`).
        InnerBigWord,
        /// The run of characters that are not blank with the blanks after it, else before it
        /// (`aW`).
        AroundBigWord,
        /// Inside the double-quoted string around the cursor, or the next in its line (`i"`).
        InnerDoubleQuote,
        /// The double-quoted string with its quotes (`a"`).
        AroundDoubleQuote,
        /// Inside the single-quoted string (`i'`).
        InnerSingleQuote,
        /// The single-quoted string with its quotes (`a'`).
        AroundSingleQuote,
        /// Inside the backtick-quoted string (`` i` ``).
        InnerBacktick,
        /// The backtick-quoted string with its backticks (`` a` ``).
        AroundBacktick,
        /// Inside the parentheses around the cursor (`i(`, `i)`, `ib`).
        InnerParen,
        /// The parentheses and what they hold (`a(`, `a)`, `ab`).
        AroundParen,
        /// Inside the braces around the cursor (`i{`, `i}`, `iB`).
        InnerBrace,
        /// The braces and what they hold (`a{`, `a}`, `aB`).
        AroundBrace,
        /// Inside the square brackets around the cursor (`i[`, `i]`).
        InnerBracket,
        /// The square brackets and what they hold (`a[`, `a]`).
        AroundBracket,
        /// Inside the angle brackets around the cursor (`i<`, `i>`).
        InnerAngle,
        /// The angle brackets and what they hold (`a<`, `a>`).
        AroundAngle,
        /// Delete to the line's end, or in a visual mode the lines selected (`D`).
        DeleteToEnd,
        /// Change to the line's end, or in a visual mode the lines selected (`C`).
        ChangeToEnd,
        /// Undo the last change, or the count's (`u`).
        Undo,
        /// Redo the last change undone, or the count's (`ctrl-r`).
        Redo,
        /// Do the last change again, the count's times (`.`).
        Repeat,
        /// Delete the character at the cursor and the count's after it (`x`).
        DeleteChar,
        /// Delete the character before the cursor and the count's before it, or in a visual mode the
        /// lines selected (`X`).
        DeleteCharBefore,
        /// Change the character at the cursor and the count's after it (`s`).
        ChangeChar,
        /// Change the cursor's line, keeping its indentation, or in a visual mode the lines selected
        /// (`S`).
        ChangeLine,
        /// Replace the character at the cursor, and the count's after it, or in a visual mode those
        /// selected, with the one typed next (`r`).
        ReplaceChar,
        /// Open a line below the cursor's, indented as it is, in insert mode (`o`).
        OpenBelow,
        /// Open a line above the cursor's in insert mode (`O`).
        OpenAbove,
        /// Enter insert mode at the line's end (`A`).
        AppendAtEnd,
        /// Enter insert mode before the line's first character that is not blank (`I`).
        InsertAtStart,
        /// Join the cursor's line with the next, or the count's lines, or in a visual mode those selected
        /// (`J`).
        JoinLines,
        /// Join lines as `J` does, adding and taking away no blanks (`gJ`).
        JoinLinesAsIs,
        /// The next run of characters that are not blank (`W`).
        NextBigWord,
        /// The start of the previous run of characters that are not blank (`B`).
        PreviousBigWord,
        /// The end of a run of characters that are not blank (`E`).
        BigWordEnd,
        /// The end of the previous word (`ge`).
        WordEndBack,
        /// The end of the previous run of characters that are not blank (`gE`).
        BigWordEndBack,
        /// The next of the character typed next in the line (`f`).
        FindForward,
        /// The previous of the character typed next in the line (`F`).
        FindBackward,
        /// Before the next of the character typed next in the line (`t`).
        TillForward,
        /// After the previous of the character typed next in the line (`T`).
        TillBackward,
        /// Repeat the last `f F t T` (`;`).
        RepeatFind,
        /// Repeat the last `f F t T` the other way (`,`).
        RepeatFindBack,
        /// The first line in view, or the count's from it (`H`).
        ScreenTop,
        /// The middle line in view (`M`).
        ScreenMiddle,
        /// The last line in view, or the count's before it (`L`).
        ScreenBottom,
        /// Scroll the cursor's line to the middle of the view (`zz`).
        ScrollCursorCenter,
        /// Scroll the cursor's line to the top of the view (`zt`).
        ScrollCursorTop,
        /// Scroll the cursor's line to the bottom of the view (`zb`).
        ScrollCursorBottom,
        /// Close the fold around the cursor (`zc`).
        CloseFold,
        /// Open the fold at the cursor (`zo`).
        OpenFold,
        /// Open or close the fold around the cursor (`za`).
        ToggleFold,
        /// Close every fold (`zM`).
        CloseAllFolds,
        /// Open every fold (`zR`).
        OpenAllFolds,
        /// Select the last visual selection again (`gv`).
        ReselectVisual,
        /// The paragraph's lines (`ip`).
        InnerParagraph,
        /// The paragraph's lines and the blank lines after it (`ap`).
        AroundParagraph,
        /// The inside of the element around the cursor (`it`).
        InnerTag,
        /// The element around the cursor with its tags (`at`).
        AroundTag,
        /// Open the box to type an ex command in (`:`): a line number, `w`, `q`, `wq`, `s`.
        ExCommand,
        /// Run one normal mode command, then return to insert mode (`ctrl-o` in insert mode).
        NormalOnce,
        /// Type the text of the register named next (`ctrl-r` in insert mode).
        InsertRegister,
        /// In the box of a search or a command, put the word at the text's cursor (`ctrl-r ctrl-w`).
        InsertCursorWord,
        /// In the box of a search or a command, go back through those typed before that start as this
        /// one does.
        TypedBefore,
        /// In the box of a search or a command, go on to those typed after.
        TypedAfter,
        /// In the box of a command, complete the file it is given, or go on to the next one.
        CompletePath,
        /// In the box of a command, complete the file it is given to the one before.
        CompletePathBack,
        /// Open the file named at the cursor, at the line after its name (`gf`).
        GoToFile,
        /// Save the file and close its tab (`ZZ`).
        SaveAndClose,
        /// Close the tab without saving (`ZQ`).
        CloseUnsaved,
        /// Indent the cursor's line by one level (`ctrl-t` in insert mode).
        IndentLine,
        /// Take one level of indentation from the cursor's line (`ctrl-d` in insert mode).
        OutdentLine,
        /// Enter insert mode at the cursor (`i`).
        Insert,
        /// Enter insert mode after the cursor (`a`).
        Append,
        /// Enter replace mode, where each character typed replaces the one at the cursor, or in a
        /// visual mode change the lines selected (`R`).
        ReplaceMode,
        /// In replace mode, move back, putting back the character replaced there
        /// (`backspace`).
        ReplaceBackspace,
        /// Return to normal mode (`escape`).
        Normal,
        /// Start or extend the count of the next motion (`1` to `9`).
        Count1,
        /// 2, in a count.
        Count2,
        /// 3, in a count.
        Count3,
        /// 4, in a count.
        Count4,
        /// 5, in a count.
        Count5,
        /// 6, in a count.
        Count6,
        /// 7, in a count.
        Count7,
        /// 8, in a count.
        Count8,
        /// 9, in a count.
        Count9,
    ]
);

/// The default bindings of the vim actions.
pub fn bindings() -> Vec<KeyBinding> {
    let normal = Some(NORMAL_CONTEXT);
    let objects = Some("VimOperator || VimVisual");
    vec![
        KeyBinding::new("h", Left, normal),
        KeyBinding::new("j", Down, normal),
        KeyBinding::new("k", Up, normal),
        KeyBinding::new("l", Right, normal),
        KeyBinding::new("w", NextWord, normal),
        KeyBinding::new("b", PreviousWord, normal),
        KeyBinding::new("e", WordEnd, normal),
        KeyBinding::new("shift-w", NextBigWord, normal),
        KeyBinding::new("shift-b", PreviousBigWord, normal),
        KeyBinding::new("shift-e", BigWordEnd, normal),
        KeyBinding::new("g e", WordEndBack, normal),
        KeyBinding::new("g shift-e", BigWordEndBack, normal),
        KeyBinding::new("f", FindForward, normal),
        KeyBinding::new("shift-f", FindBackward, normal),
        KeyBinding::new("t", TillForward, normal),
        KeyBinding::new("shift-t", TillBackward, normal),
        KeyBinding::new(";", RepeatFind, normal),
        KeyBinding::new(",", RepeatFindBack, normal),
        KeyBinding::new("shift-h", ScreenTop, normal),
        KeyBinding::new("shift-m", ScreenMiddle, normal),
        KeyBinding::new("shift-l", ScreenBottom, normal),
        KeyBinding::new("z z", ScrollCursorCenter, normal),
        KeyBinding::new("z t", ScrollCursorTop, normal),
        KeyBinding::new("z b", ScrollCursorBottom, normal),
        KeyBinding::new("z c", CloseFold, normal),
        KeyBinding::new("z o", OpenFold, normal),
        KeyBinding::new("z a", ToggleFold, normal),
        KeyBinding::new("z shift-m", CloseAllFolds, normal),
        KeyBinding::new("z shift-r", OpenAllFolds, normal),
        KeyBinding::new("g v", ReselectVisual, Some(PLAIN_NORMAL)),
        KeyBinding::new("0", LineStart, normal),
        KeyBinding::new("^", FirstNonBlank, normal),
        KeyBinding::new("$", LineEnd, normal),
        KeyBinding::new("g g", FileStart, normal),
        KeyBinding::new("shift-g", FileEnd, normal),
        KeyBinding::new("}", ParagraphForward, normal),
        KeyBinding::new("{", ParagraphBack, normal),
        KeyBinding::new("%", MatchingBracket, normal),
        KeyBinding::new(")", SentenceForward, normal),
        KeyBinding::new("(", SentenceBack, normal),
        KeyBinding::new("+", LineBelow, normal),
        KeyBinding::new("-", LineAbove, normal),
        KeyBinding::new("_", LineOn, normal),
        KeyBinding::new("|", Column, normal),
        KeyBinding::new("ctrl-d", HalfPageDown, normal),
        KeyBinding::new("ctrl-u", HalfPageUp, normal),
        // At the editor's depth: its own `ctrl-e` (macOS) and `ctrl-y` (redo elsewhere) would
        // win from deeper.
        KeyBinding::new("ctrl-e", ScrollDown, Some(NORMAL_EDITOR_CONTEXT)),
        KeyBinding::new("ctrl-y", ScrollUp, Some(NORMAL_EDITOR_CONTEXT)),
        // Also at the editor's depth: it binds `ctrl-f` (search, or right on macOS) and `ctrl-b`
        // (left on macOS), and the window's `ctrl-b` shows the file tree.
        KeyBinding::new("ctrl-f", PageForward, Some(NORMAL_EDITOR_CONTEXT)),
        KeyBinding::new("ctrl-b", PageBack, Some(NORMAL_EDITOR_CONTEXT)),
        KeyBinding::new("ctrl-f", crate::PageDown, Some(DIFF_CONTEXT)),
        KeyBinding::new("ctrl-b", crate::PageUp, Some(DIFF_CONTEXT)),
        // Window commands, in place of closing the tab (WORKSP-4).
        KeyBinding::new("ctrl-w", WindowCommand, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-w h", crate::FocusPaneLeft, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-w j", crate::FocusPaneBelow, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-w k", crate::FocusPaneAbove, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-w l", crate::FocusPaneRight, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-w left", crate::FocusPaneLeft, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-w down", crate::FocusPaneBelow, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-w up", crate::FocusPaneAbove, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-w right", crate::FocusPaneRight, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-w shift-w", crate::PreviousPane, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-w w", crate::NextPane, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-w ctrl-w", crate::NextPane, Some(WINDOW_CONTEXT)),
        KeyBinding::new("g t", crate::NextTab, Some(WINDOW_CONTEXT)),
        KeyBinding::new("g shift-t", crate::PreviousTab, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-w v", crate::SplitFileRight, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-w s", crate::SplitFileDown, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-^", crate::ShowPrevious, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-6", crate::ShowPrevious, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-w c", crate::CloseTab, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-w q", crate::CloseTab, Some(WINDOW_CONTEXT)),
        // As escape in every mode, over the editor's and the window's.
        KeyBinding::new("ctrl-[", Normal, Some(NORMAL_EDITOR_CONTEXT)),
        KeyBinding::new("ctrl-[", Normal, Some(PENDING_EDITOR_CONTEXT)),
        KeyBinding::new("ctrl-[", Normal, Some(SEARCH_BOX_CONTEXT)),
        KeyBinding::new("up", TypedBefore, Some(SEARCH_BOX_CONTEXT)),
        KeyBinding::new("down", TypedAfter, Some(SEARCH_BOX_CONTEXT)),
        KeyBinding::new("ctrl-p", TypedBefore, Some(SEARCH_BOX_CONTEXT)),
        KeyBinding::new("ctrl-n", TypedAfter, Some(SEARCH_BOX_CONTEXT)),
        KeyBinding::new("tab", CompletePath, Some(SEARCH_BOX_CONTEXT)),
        KeyBinding::new("shift-tab", CompletePathBack, Some(SEARCH_BOX_CONTEXT)),
        KeyBinding::new("ctrl-r", InsertRegister, Some(SEARCH_BOX_CONTEXT)),
        KeyBinding::new("ctrl-r ctrl-w", InsertCursorWord, Some(SEARCH_BOX_CONTEXT)),
        // As in every text box with vim's keys on: `ctrl-w` closed the tab.
        KeyBinding::new("ctrl-w", DeleteToPreviousWordStart, Some(TEXT_CONTEXT)),
        KeyBinding::new("ctrl-u", DeleteToBeginningOfLine, Some(TEXT_CONTEXT)),
        KeyBinding::new("ctrl-h", Backspace, Some(TEXT_CONTEXT)),
        // Insert mode's keys, over the editor's and the window's.
        KeyBinding::new("ctrl-[", Normal, Some(INSERT_EDITOR_CONTEXT)),
        KeyBinding::new("ctrl-o", NormalOnce, Some(INSERT_EDITOR_CONTEXT)),
        KeyBinding::new("ctrl-r", InsertRegister, Some(INSERT_EDITOR_CONTEXT)),
        KeyBinding::new(
            "ctrl-w",
            DeleteToPreviousWordStart,
            Some(INSERT_EDITOR_CONTEXT),
        ),
        KeyBinding::new(
            "ctrl-u",
            DeleteToBeginningOfLine,
            Some(INSERT_EDITOR_CONTEXT),
        ),
        KeyBinding::new("ctrl-h", Backspace, Some(INSERT_EDITOR_CONTEXT)),
        KeyBinding::new("ctrl-t", IndentLine, Some(INSERT_EDITOR_CONTEXT)),
        KeyBinding::new("ctrl-d", OutdentLine, Some(INSERT_EDITOR_CONTEXT)),
        // After insert mode's, so these win in replace mode.
        KeyBinding::new("backspace", ReplaceBackspace, Some(REPLACE_EDITOR_CONTEXT)),
        KeyBinding::new("ctrl-h", ReplaceBackspace, Some(REPLACE_EDITOR_CONTEXT)),
        KeyBinding::new("shift-r", ReplaceMode, Some(NO_OPERATOR)),
        KeyBinding::new("g d", GoToDefinition, normal),
        KeyBinding::new("g f", GoToFile, normal),
        KeyBinding::new("shift-z shift-z", SaveAndClose, Some(PLAIN_NORMAL)),
        KeyBinding::new("shift-z shift-q", CloseUnsaved, Some(PLAIN_NORMAL)),
        KeyBinding::new("ctrl-]", GoToDefinition, Some(NORMAL_EDITOR_CONTEXT)),
        KeyBinding::new("shift-k", ShowHover, normal),
        // Jumps are the view's locations to go back to (WORKSP-6).
        KeyBinding::new("ctrl-o", crate::GoBack, Some(WINDOW_CONTEXT)),
        KeyBinding::new("ctrl-i", crate::GoForward, Some(WINDOW_CONTEXT)),
        KeyBinding::new("/", SearchForward, normal),
        KeyBinding::new("?", SearchBackward, normal),
        KeyBinding::new(":", ExCommand, normal),
        KeyBinding::new("n", SearchNext, normal),
        KeyBinding::new("shift-n", SearchPrevious, normal),
        KeyBinding::new("*", SearchWord, normal),
        KeyBinding::new("#", SearchWordBackward, normal),
        KeyBinding::new("g *", SearchText, normal),
        KeyBinding::new("g #", SearchTextBackward, normal),
        KeyBinding::new("g n", SelectMatch, normal),
        KeyBinding::new("g shift-n", SelectMatchBack, normal),
        KeyBinding::new("g ;", OlderChange, normal),
        KeyBinding::new("g ,", NewerChange, normal),
        KeyBinding::new("g i", InsertAgain, Some(PLAIN_NORMAL)),
        KeyBinding::new("&", RepeatSubstitute, Some(PLAIN_NORMAL)),
        KeyBinding::new("g &", RepeatSubstituteEverywhere, Some(PLAIN_NORMAL)),
        KeyBinding::new("m", SetMark, normal),
        KeyBinding::new("'", GoToMarkLine, normal),
        KeyBinding::new("`", GoToMark, normal),
        KeyBinding::new("] d", crate::NextProblem, normal),
        KeyBinding::new("[ d", crate::PreviousProblem, normal),
        KeyBinding::new("] q", crate::NextResult, normal),
        KeyBinding::new("[ q", crate::PreviousResult, normal),
        // The agent's activity (WORKSP-10).
        KeyBinding::new("] a", crate::NextActivity, normal),
        KeyBinding::new("[ a", crate::PreviousActivity, normal),
        KeyBinding::new("v", Visual, normal),
        // The file tree.
        KeyBinding::new("j", crate::SelectNext, Some(TREE_CONTEXT)),
        KeyBinding::new("k", crate::SelectPrevious, Some(TREE_CONTEXT)),
        KeyBinding::new("l", crate::OpenDirectory, Some(TREE_CONTEXT)),
        KeyBinding::new("h", crate::CloseDirectory, Some(TREE_CONTEXT)),
        KeyBinding::new("o", crate::Confirm, Some(TREE_CONTEXT)),
        KeyBinding::new("a", crate::NewFile, Some(TREE_CONTEXT)),
        KeyBinding::new("shift-a", crate::NewFolder, Some(TREE_CONTEXT)),
        KeyBinding::new("r", crate::RenameFile, Some(TREE_CONTEXT)),
        KeyBinding::new("d", crate::TrashFile, Some(TREE_CONTEXT)),
        KeyBinding::new("ctrl-d", crate::PageDown, Some(TREE_CONTEXT)),
        KeyBinding::new("ctrl-u", crate::PageUp, Some(TREE_CONTEXT)),
        KeyBinding::new("/", crate::FindEverywhere, Some(TREE_CONTEXT)),
        KeyBinding::new("g g", FileStart, Some(TREE_CONTEXT)),
        KeyBinding::new("shift-g", FileEnd, Some(TREE_CONTEXT)),
        // The pull request and issue list.
        KeyBinding::new("j", crate::SelectNext, Some(PICKER_CONTEXT)),
        KeyBinding::new("k", crate::SelectPrevious, Some(PICKER_CONTEXT)),
        KeyBinding::new("j", crate::SelectNext, Some(LIST_CONTEXT)),
        KeyBinding::new("k", crate::SelectPrevious, Some(LIST_CONTEXT)),
        KeyBinding::new("o", crate::Confirm, Some(LIST_CONTEXT)),
        KeyBinding::new("ctrl-d", crate::PageDown, Some(LIST_CONTEXT)),
        KeyBinding::new("ctrl-u", crate::PageUp, Some(LIST_CONTEXT)),
        KeyBinding::new("/", crate::SearchCommits, Some("CommitGraph && VimList")),
        KeyBinding::new("shift-j", crate::MoveCommitDown, Some("Rebase && VimList")),
        KeyBinding::new("shift-k", crate::MoveCommitUp, Some("Rebase && VimList")),
        KeyBinding::new("g g", FileStart, Some(LIST_CONTEXT)),
        KeyBinding::new("shift-g", FileEnd, Some(LIST_CONTEXT)),
        // The conflict view, as git-conflict.nvim and vim-unimpaired have them.
        KeyBinding::new("] x", crate::NextConflict, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("[ x", crate::PreviousConflict, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("] c", crate::NextConflict, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("[ c", crate::PreviousConflict, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("c o", crate::AcceptOurs, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("c t", crate::AcceptTheirs, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("c b", crate::AcceptOursThenTheirs, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new(
            "c shift-b",
            crate::AcceptTheirsThenOurs,
            Some(CONFLICTS_CONTEXT),
        ),
        KeyBinding::new("c a", crate::AcceptBase, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("u", crate::UndoChoice, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("i", crate::EditResult, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("shift-i", crate::EditWholeResult, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("j", crate::LineDown, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("k", crate::LineUp, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("ctrl-d", crate::PageDown, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("ctrl-u", crate::PageUp, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("g g", FileStart, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("shift-g", FileEnd, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("g d", crate::GoToDefinition, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("/", crate::FindInConflicts, Some(CONFLICTS_CONTEXT)),
        KeyBinding::new("n", crate::FindNext, Some(CONFLICTS_CONTEXT)),
        // `N` goes back through the search once there is one, as `n` goes on; before, it goes
        // on through the conflicts as it does without vim.
        KeyBinding::new(
            "shift-n",
            crate::FindPrevious,
            Some("VimConflicts && Searching"),
        ),
        // Diff views move by rows.
        KeyBinding::new("j", crate::LineDown, Some(DIFF_CONTEXT)),
        KeyBinding::new("k", crate::LineUp, Some(DIFF_CONTEXT)),
        KeyBinding::new("h", crate::CaretLeft, Some(DIFF_CONTEXT)),
        KeyBinding::new("l", crate::CaretRight, Some(DIFF_CONTEXT)),
        KeyBinding::new("shift-j", crate::ExtendDown, Some(DIFF_CONTEXT)),
        KeyBinding::new("shift-k", crate::ExtendUp, Some(DIFF_CONTEXT)),
        KeyBinding::new("ctrl-d", crate::PageDown, Some(DIFF_CONTEXT)),
        KeyBinding::new("ctrl-u", crate::PageUp, Some(DIFF_CONTEXT)),
        KeyBinding::new("g g", FileStart, Some(DIFF_CONTEXT)),
        KeyBinding::new("shift-g", FileEnd, Some(DIFF_CONTEXT)),
        KeyBinding::new("] c", crate::NextChange, Some(DIFF_CONTEXT)),
        KeyBinding::new("[ c", crate::PreviousChange, Some(DIFF_CONTEXT)),
        KeyBinding::new("] m", crate::NextDeclaration, Some(DIFF_CONTEXT)),
        KeyBinding::new("[ m", crate::PreviousDeclaration, Some(DIFF_CONTEXT)),
        KeyBinding::new("] f", crate::NextFile, Some(DIFF_CONTEXT)),
        KeyBinding::new("[ f", crate::PreviousFile, Some(DIFF_CONTEXT)),
        KeyBinding::new("] t", crate::NextComment, Some(DIFF_CONTEXT)),
        KeyBinding::new("[ t", crate::PreviousComment, Some(DIFF_CONTEXT)),
        KeyBinding::new("] d", crate::NextProblem, Some(DIFF_CONTEXT)),
        KeyBinding::new("[ d", crate::PreviousProblem, Some(DIFF_CONTEXT)),
        KeyBinding::new("] q", crate::NextResult, Some(DIFF_CONTEXT)),
        KeyBinding::new("[ q", crate::PreviousResult, Some(DIFF_CONTEXT)),
        KeyBinding::new("] a", crate::NextActivity, Some(DIFF_CONTEXT)),
        KeyBinding::new("[ a", crate::PreviousActivity, Some(DIFF_CONTEXT)),
        KeyBinding::new("g d", crate::OpenInCode, Some(DIFF_CONTEXT)),
        KeyBinding::new("y", Yank, Some(DIFF_CONTEXT)),
        KeyBinding::new("shift-v", VisualLine, Some(DIFF_CONTEXT)),
        KeyBinding::new("w", NextWord, Some(DIFF_CONTEXT)),
        KeyBinding::new("b", PreviousWord, Some(DIFF_CONTEXT)),
        KeyBinding::new("0", LineStart, Some(DIFF_CONTEXT)),
        KeyBinding::new("^", FirstNonBlank, Some(DIFF_CONTEXT)),
        KeyBinding::new("$", LineEnd, Some(DIFF_CONTEXT)),
        KeyBinding::new("}", ParagraphForward, Some(DIFF_CONTEXT)),
        KeyBinding::new("{", ParagraphBack, Some(DIFF_CONTEXT)),
        KeyBinding::new("*", SearchWord, Some(DIFF_CONTEXT)),
        KeyBinding::new("#", SearchWordBackward, Some(DIFF_CONTEXT)),
        KeyBinding::new("ctrl-e", ScrollDown, Some(DIFF_CONTEXT)),
        KeyBinding::new("ctrl-y", ScrollUp, Some(DIFF_CONTEXT)),
        KeyBinding::new("z z", ScrollCursorCenter, Some(DIFF_CONTEXT)),
        KeyBinding::new("z t", ScrollCursorTop, Some(DIFF_CONTEXT)),
        KeyBinding::new("z b", ScrollCursorBottom, Some(DIFF_CONTEXT)),
        KeyBinding::new("shift-h", ScreenTop, Some(DIFF_CONTEXT)),
        KeyBinding::new("shift-m", ScreenMiddle, Some(DIFF_CONTEXT)),
        KeyBinding::new("shift-l", ScreenBottom, Some(DIFF_CONTEXT)),
        KeyBinding::new("1", Count1, Some(DIFF_CONTEXT)),
        KeyBinding::new("2", Count2, Some(DIFF_CONTEXT)),
        KeyBinding::new("3", Count3, Some(DIFF_CONTEXT)),
        KeyBinding::new("4", Count4, Some(DIFF_CONTEXT)),
        KeyBinding::new("5", Count5, Some(DIFF_CONTEXT)),
        KeyBinding::new("6", Count6, Some(DIFF_CONTEXT)),
        KeyBinding::new("7", Count7, Some(DIFF_CONTEXT)),
        KeyBinding::new("8", Count8, Some(DIFF_CONTEXT)),
        KeyBinding::new("9", Count9, Some(DIFF_CONTEXT)),
        KeyBinding::new("/", crate::FindInDiff, Some(DIFF_CONTEXT)),
        KeyBinding::new("n", crate::FindNext, Some(DIFF_CONTEXT)),
        KeyBinding::new("shift-n", crate::FindPrevious, Some(DIFF_CONTEXT)),
        KeyBinding::new("shift-v", VisualLine, normal),
        KeyBinding::new("o", SwapEnds, Some(VISUAL_CONTEXT)),
        // At the editor's depth, over its paste.
        KeyBinding::new("ctrl-v", VisualBlock, Some(NORMAL_EDITOR_CONTEXT)),
        KeyBinding::new("shift-i", BlockInsertStart, Some(VISUAL_CONTEXT)),
        KeyBinding::new("shift-a", BlockAppend, Some(VISUAL_CONTEXT)),
        KeyBinding::new("y", Yank, Some(VISUAL_CONTEXT)),
        // Not in the visual modes, where y alone copies the selection.
        KeyBinding::new("y", YankOperator, Some(NOT_VISUAL)),
        KeyBinding::new("shift-y", YankLines, normal),
        KeyBinding::new(">", Indent, normal),
        KeyBinding::new("<", Outdent, normal),
        KeyBinding::new("g u", Lowercase, Some(NOT_VISUAL)),
        KeyBinding::new("g shift-u", Uppercase, Some(NOT_VISUAL)),
        KeyBinding::new("g ~", ToggleCase, Some(NOT_VISUAL)),
        // `guu`, `gUU`, and `g~~` take the lines, as `gugu` does.
        KeyBinding::new("u", Lowercase, Some(OPERATOR_CONTEXT)),
        KeyBinding::new("shift-u", Uppercase, Some(OPERATOR_CONTEXT)),
        KeyBinding::new("~", ToggleCase, Some(OPERATOR_CONTEXT)),
        KeyBinding::new("u", Lowercase, Some(VISUAL_CONTEXT)),
        KeyBinding::new("shift-u", Uppercase, Some(VISUAL_CONTEXT)),
        KeyBinding::new("~", ToggleCase, Some(VISUAL_CONTEXT)),
        KeyBinding::new("~", ToggleCaseHere, Some(PLAIN_NORMAL)),
        KeyBinding::new("g c", Comment, normal),
        KeyBinding::new("=", Reindent, normal),
        KeyBinding::new("q", RecordMacro, Some(PLAIN_NORMAL)),
        KeyBinding::new("@", PlayMacro, Some(PLAIN_NORMAL)),
        KeyBinding::new("i p", InnerParagraph, objects),
        KeyBinding::new("a p", AroundParagraph, objects),
        KeyBinding::new("i t", InnerTag, objects),
        KeyBinding::new("a t", AroundTag, objects),
        KeyBinding::new("i w", InnerWord, objects),
        KeyBinding::new("a w", AroundWord, objects),
        KeyBinding::new("i shift-w", InnerBigWord, objects),
        KeyBinding::new("a shift-w", AroundBigWord, objects),
        KeyBinding::new("i \"", InnerDoubleQuote, objects),
        KeyBinding::new("a \"", AroundDoubleQuote, objects),
        KeyBinding::new("i '", InnerSingleQuote, objects),
        KeyBinding::new("a '", AroundSingleQuote, objects),
        KeyBinding::new("i `", InnerBacktick, objects),
        KeyBinding::new("a `", AroundBacktick, objects),
        KeyBinding::new("i (", InnerParen, objects),
        KeyBinding::new("i )", InnerParen, objects),
        KeyBinding::new("i b", InnerParen, objects),
        KeyBinding::new("a (", AroundParen, objects),
        KeyBinding::new("a )", AroundParen, objects),
        KeyBinding::new("a b", AroundParen, objects),
        KeyBinding::new("i {", InnerBrace, objects),
        KeyBinding::new("i }", InnerBrace, objects),
        KeyBinding::new("i shift-b", InnerBrace, objects),
        KeyBinding::new("a {", AroundBrace, objects),
        KeyBinding::new("a }", AroundBrace, objects),
        KeyBinding::new("a shift-b", AroundBrace, objects),
        KeyBinding::new("i [", InnerBracket, objects),
        KeyBinding::new("i ]", InnerBracket, objects),
        KeyBinding::new("a [", AroundBracket, objects),
        KeyBinding::new("a ]", AroundBracket, objects),
        KeyBinding::new("i <", InnerAngle, objects),
        KeyBinding::new("i >", InnerAngle, objects),
        KeyBinding::new("a <", AroundAngle, objects),
        KeyBinding::new("a >", AroundAngle, objects),
        KeyBinding::new("p", PutAfter, normal),
        KeyBinding::new("shift-p", PutBefore, normal),
        KeyBinding::new("g p", PutAfterMoving, normal),
        KeyBinding::new("g shift-p", PutBeforeMoving, normal),
        // At the editor's depth, over its select all and cut.
        KeyBinding::new("ctrl-a", Increment, Some(NORMAL_EDITOR_CONTEXT)),
        KeyBinding::new("ctrl-x", Decrement, Some(NORMAL_EDITOR_CONTEXT)),
        KeyBinding::new("\"", UseRegister, normal),
        KeyBinding::new("d", Delete, normal),
        KeyBinding::new("c", Change, normal),
        // `gcc` takes the lines.
        KeyBinding::new("c", Comment, Some(COMMENT_CONTEXT)),
        KeyBinding::new("shift-d", DeleteToEnd, normal),
        KeyBinding::new("shift-c", ChangeToEnd, normal),
        KeyBinding::new("u", Undo, Some(PLAIN_NORMAL)),
        // At the editor's depth, as for `ctrl-f`.
        KeyBinding::new("ctrl-r", Redo, Some(NORMAL_EDITOR_CONTEXT)),
        KeyBinding::new(".", Repeat, Some(PLAIN_NORMAL)),
        KeyBinding::new("x", DeleteChar, normal),
        KeyBinding::new("shift-x", DeleteCharBefore, Some(NO_OPERATOR)),
        KeyBinding::new("s", ChangeChar, normal),
        KeyBinding::new("shift-s", ChangeLine, Some(NO_OPERATOR)),
        KeyBinding::new("r", ReplaceChar, Some(NO_OPERATOR)),
        KeyBinding::new("o", OpenBelow, Some(PLAIN_NORMAL)),
        KeyBinding::new("shift-o", OpenAbove, Some(PLAIN_NORMAL)),
        KeyBinding::new("shift-a", AppendAtEnd, Some(PLAIN_NORMAL)),
        KeyBinding::new("shift-i", InsertAtStart, Some(PLAIN_NORMAL)),
        KeyBinding::new("shift-j", JoinLines, Some(NO_OPERATOR)),
        KeyBinding::new("g shift-j", JoinLinesAsIs, Some(NO_OPERATOR)),
        // Where `i` and `a` start text objects, they do not wait to tell which is meant.
        KeyBinding::new("i", Insert, Some(PLAIN_NORMAL)),
        KeyBinding::new("a", Append, Some(PLAIN_NORMAL)),
        KeyBinding::new("1", Count1, normal),
        KeyBinding::new("2", Count2, normal),
        KeyBinding::new("3", Count3, normal),
        KeyBinding::new("4", Count4, normal),
        KeyBinding::new("5", Count5, normal),
        KeyBinding::new("6", Count6, normal),
        KeyBinding::new("7", Count7, normal),
        KeyBinding::new("8", Count8, normal),
        KeyBinding::new("9", Count9, normal),
    ]
}

/// Whether `action` goes on with the command of an operator that waits: a motion, a text object,
/// an operator, or a count.
fn after_operator(action: &dyn Action) -> bool {
    macro_rules! any {
        ($($action:ty),* $(,)?) => { $(action.as_any().is::<$action>())||* };
    }
    let motion = any!(
        Left,
        Down,
        Up,
        Right,
        NextWord,
        PreviousWord,
        WordEnd,
        NextBigWord,
        PreviousBigWord,
        BigWordEnd,
        WordEndBack,
        BigWordEndBack,
        LineStart,
        FirstNonBlank,
        LineEnd,
        FileStart,
        FileEnd,
        ParagraphForward,
        ParagraphBack,
        MatchingBracket,
        SentenceForward,
        SentenceBack,
        LineBelow,
        LineAbove,
        LineOn,
        Column,
        FindForward,
        FindBackward,
        TillForward,
        TillBackward,
        RepeatFind,
        RepeatFindBack,
        ScreenTop,
        ScreenMiddle,
        ScreenBottom,
        SearchForward,
        SearchBackward,
        SearchNext,
        SearchPrevious,
        SearchWord,
        SearchWordBackward,
        SearchText,
        SearchTextBackward,
        SelectMatch,
        SelectMatchBack,
        GoToMark,
        GoToMarkLine,
    );
    let object = any!(
        InnerWord,
        AroundWord,
        InnerBigWord,
        AroundBigWord,
        InnerDoubleQuote,
        AroundDoubleQuote,
        InnerSingleQuote,
        AroundSingleQuote,
        InnerBacktick,
        AroundBacktick,
        InnerParen,
        AroundParen,
        InnerBrace,
        AroundBrace,
        InnerBracket,
        AroundBracket,
        InnerAngle,
        AroundAngle,
        InnerParagraph,
        AroundParagraph,
        InnerTag,
        AroundTag,
    );
    let operator = any!(
        Delete,
        Change,
        YankOperator,
        Indent,
        Outdent,
        Lowercase,
        Uppercase,
        ToggleCase,
        Comment,
        Reindent,
    );
    let count = any!(
        Count1, Count2, Count3, Count4, Count5, Count6, Count7, Count8, Count9,
    );
    motion || object || operator || count || any!(Normal)
}

/// Whether `keystroke` is escape, or `ctrl-[`, which is escape in vim.
fn is_escape(keystroke: &gpui::Keystroke) -> bool {
    keystroke.key == "escape" || (keystroke.key == "[" && keystroke.modifiers.control)
}

/// The count of a command with `before` typed before its operator and `after` after it: `2d3w`
/// is `d6w`.
fn both_counts(before: Option<usize>, after: Option<usize>) -> Option<usize> {
    match (before, after) {
        (Some(a), Some(b)) => Some(a.saturating_mul(b)),
        (a, b) => a.or(b),
    }
}

/// What replace mode typed at byte `at`: a character in place of `was` (`None` past a
/// line's end), or a line break with the indent after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replaced {
    pub at: usize,
    pub was: Option<char>,
    pub line_break: bool,
}

/// A file of more bytes than this has its search matches filled only around what is in view.
pub(crate) const LARGE_TEXT: usize = 200_000;

/// How many rows each way past those in view a large file's matches are filled.
pub(crate) const MATCH_MARGIN: usize = 200;

/// What the search matches filled are of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Matched {
    /// The search's pattern, and whether it matches whole words.
    pub search: (String, bool),
    /// The rows searched, in a large file.
    pub rows: Option<std::ops::Range<usize>>,
    /// The match that the search typed would go to, filled more.
    pub next: Option<std::ops::Range<usize>>,
}

/// What a search that is being typed finds, shown before it is entered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trying {
    /// What is typed so far.
    pub pattern: String,
    /// The match it would go to.
    pub next: Option<std::ops::Range<usize>>,
    /// What the line it is typed in says: which match that is, or that there is none.
    pub said: String,
    /// How far the view was scrolled when the search began.
    from: gpui::Pixels,
}

/// `typed`, from the directory `dir` of the repository at `root`, as a path from that root;
/// `None` when it leads out of it.
fn from_root(root: &Path, dir: &Path, typed: &str) -> Option<PathBuf> {
    let typed = Path::new(typed);
    let joined = match typed.is_absolute() {
        true => typed.strip_prefix(root).ok()?.to_path_buf(),
        false => dir.join(typed),
    };
    let mut path = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::Normal(part) => path.push(part),
            Component::CurDir => {}
            Component::ParentDir if path.pop() => {}
            _ => return None,
        }
    }
    Some(path).filter(|path| !path.as_os_str().is_empty())
}

/// What a fold key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fold {
    Close,
    Open,
    Toggle,
    CloseAll,
    OpenAll,
}

/// Marks by [`CodeView::mark_key`].
pub type Marks = std::collections::HashMap<(PathBuf, char), Location>;

/// A line and a character column of a file, both from 0. Unlike a byte it can follow edits.
pub type Spot = (usize, usize);

/// The last selection of a visual mode, for `gv` and `'<,'>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selected {
    pub anchor: Spot,
    pub head: Spot,
    /// As in [`Selecting`].
    pub line: bool,
    pub block: bool,
    pub to_end: bool,
}

/// What vim mode knows of a file's text: its changes, for `u`, and the places left in it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct History {
    /// The text that the places kept in the file, here, in [`Vim::marks`], and in the view's
    /// history, are of: see [`CodeView::follow_lines`].
    pub placed: Option<Rope>,
    /// The text as of the last change `u` knows of, from when vim mode first saw it.
    pub shadow: Option<String>,
    /// Whether the text changed since [`History::shadow`] was taken.
    pub changed: bool,
    /// The changes `u` undoes, the last one last.
    pub undo: Vec<vim::Change>,
    /// The changes undone, which `ctrl-r` redoes, the last one undone last.
    pub redo: Vec<vim::Change>,
    /// The marks from before and after each change of [`History::undo`]: undoing it puts back
    /// the ones from before, as vim does, of those not set or moved since.
    pub undo_marks: Vec<(Marks, Marks)>,
    /// The same of each change of [`History::redo`], for redoing it.
    pub redo_marks: Vec<(Marks, Marks)>,
    /// The marks from before the text changed, when it did since [`History::shadow`] was taken.
    pub marks_before: Option<Marks>,
    /// Where each change of [`History::undo`] was made, for `g;`.
    pub undo_at: Vec<Spot>,
    /// The change of [`History::undo`] `g;` and `g,` last went to, until the next change.
    pub change_index: Option<usize>,
    /// Where insert mode was last left, for `gi`.
    pub last_insert: Option<Spot>,
    /// The last visual selection, which `gv` selects again.
    pub last_visual: Option<Selected>,
}

/// A code view's vim state.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Vim {
    /// Whether the view is in insert mode rather than normal mode.
    pub insert: bool,
    /// The count typed for the next motion.
    pub count: Option<usize>,
    /// The direction (forward when true) of the search being typed, while one is.
    pub typing: Option<bool>,
    /// What the search being typed finds.
    pub trying: Option<Trying>,
    /// What was put in the box for what was typed there, until something is typed again.
    pub offered: Option<Offered>,
    /// The last search made here or repeated, whose matches are filled: `n` takes the last one of
    /// any file, [`Shared::search`].
    pub search: Option<Search>,
    /// Whether the last search's matches are filled: from a search until `:noh`.
    pub highlight: bool,
    /// Whether the text changed since the matches filled were found.
    pub matches_stale: bool,
    /// The selection of a visual mode, while in one.
    pub visual: Option<Selecting>,
    /// The marks set in the view, by [`CodeView::mark_key`]: a lowercase letter's in its file,
    /// another's in any.
    pub marks: Marks,
    /// The command waiting for a mark's letter.
    pub pending: Option<Pending>,
    /// The operator waiting for a motion, with the count typed before it.
    pub operator: Option<(Operator, Option<usize>)>,
    /// The register typed with `"` for the next command.
    pub register: Option<char>,
    /// The keys typed since the view was last in plain normal mode, for `.`.
    pub recording: Vec<gpui::Keystroke>,
    /// Whether the text changed while [`Vim::recording`] was typed.
    pub edited: bool,
    /// The shown file's changes.
    pub history: History,
    /// The changes of the files navigated away from, by path.
    pub left: std::collections::HashMap<PathBuf, History>,
    /// The last `f F t T`: its character, and whether it went forward and stopped before it.
    pub find: Option<(char, bool, bool)>,
    /// Whether the box open is for an ex command rather than a search.
    pub ex: bool,
    /// Set by `ctrl-o` in insert mode: false until that key is done, then true until the
    /// command after it is, when insert mode returns.
    pub insert_once: Option<bool>,
    /// In replace mode, what it typed since it started, which backspace takes back.
    pub replacing: Option<Vec<Replaced>>,
    /// Replace mode entered with a count: how many more times, and the byte it started at.
    pub replace_times: Option<(usize, usize)>,
    /// Insert mode started on a block, until escape.
    pub block_insert: Option<BlockInsert>,
    /// Insert mode started with a count, until escape.
    pub insert_times: Option<InsertTimes>,
    /// Whether the last key but escape was one that starts a line with an indentation (`o`, `cc`,
    /// enter), which escape takes back.
    pub indented: bool,
    /// The column `j` and `k` keep (`usize::MAX` after `$`: each line's end), and the byte they
    /// left the cursor at; another place starts from the cursor's column again.
    pub column: Option<(usize, usize)>,
}

impl Vim {
    /// Whether any place in the shown file, at `path`, is kept: a mark, a change, the last insert,
    /// or the last selection.
    pub(crate) fn keeps_places(&self, path: &Path) -> bool {
        let history = &self.history;
        !history.undo_at.is_empty()
            || history.last_insert.is_some()
            || history.last_visual.is_some()
            || self.marks.values().any(|mark| mark.path == path)
    }
}

/// Keys that `@` or `.` types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Played {
    keys: Vec<gpui::Keystroke>,
    /// Which of them is next.
    next: usize,
    /// How many times they are typed, counting this one.
    times: usize,
    /// Whether they are the change `.` repeats, which stays the one it repeats.
    repeat: bool,
    /// How many macros, each played by the one before, they are the last of.
    depth: usize,
}

impl Played {
    /// Whether all of them were typed, as often as asked.
    fn done(&self) -> bool {
        self.next == self.keys.len() && self.times <= 1
    }
}

/// Text a yank or delete kept, and whether it is whole lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Register {
    pub text: String,
    pub linewise: bool,
    /// Copied from block visual mode: its lines put down a column.
    pub block: bool,
}

/// A command that takes the letter typed after it.
#[derive(Debug, Clone, PartialEq)]
pub enum Pending {
    /// `m`
    SetMark,
    /// `'`
    MarkLine,
    /// `` ` ``
    Mark,
    /// `"`
    Register,
    /// `ctrl-r` in insert mode: the register to type.
    InsertRegister,
    /// `r`, with the count typed before it.
    Replace(Option<usize>),
    /// `f F t T`: forward, and before (or after) the character; with the count typed before.
    Find(bool, bool, Option<usize>),
    /// `q`: the register to record in.
    Record,
    /// `@`: the register to play, with the count typed before.
    Play(Option<usize>),
    /// `:s` with `c`: what to do with the match it is at.
    Substitute(Box<Asking>),
}

/// A `:s` with `c`, which asks at each match.
#[derive(Debug, Clone, PartialEq)]
pub struct Asking {
    /// The matches not yet answered for, by their place in the text now. It asks about the first.
    left: std::collections::VecDeque<vim::Substitution>,
    /// How many there were.
    total: usize,
    /// What replaces them, as typed.
    with: String,
    /// The lines changed, as counted when it began.
    lines: std::collections::BTreeSet<usize>,
    /// The text now.
    text: Rope,
}

/// A visual mode's selection: from the character at `anchor` to the one at `head`, the
/// cursor, or the whole lines of both when `line`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selecting {
    pub anchor: usize,
    pub head: usize,
    pub line: bool,
    /// Block visual mode: the columns between the two ends, on each line between them.
    pub block: bool,
    /// Block visual mode after `$`: each line to its end, until a motion across lines.
    pub to_end: bool,
}

/// What the commands that take the lines selected in a visual mode take in block visual mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InBlock {
    /// Each line from the block's left side to its end (`D`, `C`).
    ToEnd,
    /// The block (`X`, `Y`).
    Block,
    /// Its whole lines (`S`, `R`).
    Lines,
}

/// Insert mode started on a block (`I`, `A`, `c`): what is typed in its first line goes in
/// the others on escape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockInsert {
    /// The byte typing started at, in the first line.
    pub at: usize,
    /// The text's length then.
    pub len: usize,
    /// The other lines (from 0).
    pub lines: Vec<usize>,
    /// The character column the typed text goes at in each.
    pub column: usize,
    /// Whether a line too short is filled with spaces to the column (`A`), or skipped.
    pub pad: bool,
    /// After `$`: the typed text goes at each line's end, not at `column`.
    pub to_end: bool,
}

/// Insert mode started with a count (`3i`, `2o`): what is typed goes in again on escape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertTimes {
    /// How many more times.
    pub times: usize,
    /// The byte typing started at, and the text then.
    pub at: usize,
    pub text: String,
    /// What each time starts with: for `o` and `O`, a line break and the indentation.
    pub line: String,
}

/// A search to repeat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search {
    pub pattern: String,
    pub forward: bool,
    /// Whether only whole words match, as for `*` and `#`.
    pub word: bool,
}

/// The box a search is typed in, entered with enter.
pub(crate) fn search_box(window: &mut Window, cx: &mut Context<CodeView>) -> Entity<InputState> {
    let input = cx.new(|cx| InputState::new(window, cx));
    cx.subscribe_in(
        &input,
        window,
        |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.vim_search_entered(window, cx),
            InputEvent::Change => this.vim_search_typed(cx),
            _ => {}
        },
    )
    .detach();
    input
}

/// The lines `ctrl-d` and `ctrl-u` move before the view has been laid out.
const HALF_PAGE: usize = 10;

/// How many macros may play one another, or one itself, before they are stopped: vim has no
/// limit, but takes `ctrl-c`.
const MAX_DEPTH: usize = 1_000;

/// The largest count taken; further digits are dropped.
const MAX_COUNT: usize = 99_999;

/// The most levels that lines selected are indented by at once.
const MAX_LEVELS: usize = 100;

impl CodeView {
    /// Whether the view is modal: the `vim` setting is on.
    /// Not while the file is drawn in the editor's place: its commands would edit text not seen.
    pub fn vim_on(&self, cx: &App) -> bool {
        crate::settings::settings(cx).vim && self.drawn.is_none() && !self.previewing()
    }

    /// Whether keys are commands rather than text: vim mode is on and the view is not in
    /// insert mode.
    pub fn vim_normal(&self, cx: &App) -> bool {
        self.vim_on(cx) && !self.vim.insert
    }

    /// The view's key contexts.
    pub(crate) fn key_contexts(&self, window: &Window, cx: &App) -> String {
        let typing = self.vim.typing.is_some() || self.going_to_line || self.renaming;
        let editor = gpui::Focusable::focus_handle(self.editor.read(cx), cx);
        let elsewhere = (window.focused(cx)).is_some_and(|focused| focused != editor);
        if self.vim_on(cx) && elsewhere && !typing {
            // Keys typed in the finder's boxes and in the editor's find bar are text too.
            return match self.lists_have_keys(window) {
                true => format!("{} {PICKER_CONTEXT}", crate::CODE_CONTEXT),
                false => crate::CODE_CONTEXT.to_owned(),
            };
        }
        if !self.vim_on(cx) {
            return crate::CODE_CONTEXT.to_owned();
        }
        let mode = match (self.vim.pending.is_some(), self.vim.insert, typing) {
            (true, ..) => PENDING_CONTEXT.to_owned(),
            // Keys typed in the search box or the line box are text, not commands.
            (_, _, true) => SEARCH_CONTEXT.to_owned(),
            (_, true, _) if self.vim.replacing.is_some() => {
                format!("{INSERT_CONTEXT} {REPLACE_CONTEXT}")
            }
            (_, true, _) => INSERT_CONTEXT.to_owned(),
            // The visual modes have normal mode's keys, and their own context for more, as does an
            // operator waiting.
            _ => match (self.vim.visual, self.vim.operator) {
                (Some(_), _) => format!("{NORMAL_CONTEXT} {VISUAL_CONTEXT}"),
                (None, Some((Operator::Comment, _))) => {
                    format!("{NORMAL_CONTEXT} {OPERATOR_CONTEXT} {COMMENT_CONTEXT}")
                }
                (None, Some(_)) => format!("{NORMAL_CONTEXT} {OPERATOR_CONTEXT}"),
                (None, None) => NORMAL_CONTEXT.to_owned(),
            },
        };
        format!("{} {FILE_CONTEXT} {mode}", crate::CODE_CONTEXT)
    }

    /// The mode, as the status line names it, when vim mode is on.
    pub fn vim_mode(&self, cx: &App) -> Option<&'static str> {
        self.vim_on(cx)
            .then_some(match (self.vim.insert, self.vim.visual) {
                (true, _) if self.vim.replacing.is_some() => "REPLACE",
                (true, _) => "INSERT",
                (false, None) if self.vim.insert_once.is_some() => "(INSERT)",
                (false, Some(Selecting { block: true, .. })) => "VISUAL BLOCK",
                (false, None) => "NORMAL",
                (false, Some(Selecting { line: false, .. })) => "VISUAL",
                (false, Some(Selecting { line: true, .. })) => "VISUAL LINE",
            })
    }

    /// The byte of the block drawn over the cursor's character: in normal and the visual
    /// modes, not while a search is typed. Insert mode keeps the editor's bar.
    pub(crate) fn vim_block(&self, cx: &App) -> Option<usize> {
        let asked = self.vim_asked().is_some_and(|asked| !asked.is_empty());
        if !self.vim_normal(cx) || self.vim.typing.is_some() || asked {
            return None;
        }
        let editor = self.editor.read(cx);
        Some(
            self.vim
                .visual
                .map_or(editor.cursor(), |visual| visual.head),
        )
    }

    /// The editor's text and the byte the cursor is at: in a visual mode the selection's
    /// moving end.
    fn vim_at(&self, cx: &App) -> (String, usize) {
        let editor = self.editor.read(cx);
        let at = self
            .vim
            .visual
            .map_or(editor.cursor(), |visual| visual.head);
        (editor.text().to_string(), at)
    }

    /// Leaves the visual mode when the editor's selection is no longer its own: a click or
    /// a move to another place changed it.
    pub(crate) fn vim_sync(&mut self, cx: &App) {
        let Some(visual) = self.vim.visual else {
            return;
        };
        let editor = self.editor.read(cx);
        // A block shows as the cursor alone, and fills of its columns.
        let range = match visual.block {
            true => visual.head..visual.head,
            false => visual_range(editor.text(), visual.anchor, visual.head, visual.line),
        };
        if editor.selected_range() != range {
            self.vim.visual = None;
        }
    }

    /// The visual mode that is on, if any.
    pub(crate) fn vim_visual_now(&mut self, cx: &App) -> Option<Selecting> {
        self.vim_sync(cx);
        self.vim.visual.filter(|_| self.vim_normal(cx))
    }

    /// After an edit that left `text`, a change of its own to undo, puts normal mode's cursor on
    /// the byte `to`, or a visual mode's selection from `anchor` to there. Leaves the visual mode
    /// without one.
    pub(crate) fn vim_place(
        &mut self,
        text: &str,
        anchor: Option<usize>,
        to: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let visual = self.vim.visual.zip(anchor);
        self.vim.visual = visual.map(|(visual, anchor)| Selecting { anchor, ..visual });
        // Not on a line break, which the cursor may be at while it types.
        let to = to.min(vim::apply(text, to, Motion::LineEnd, None));
        self.vim_go(text, to, window, cx);
        self.vim_edited(cx);
    }

    /// Adds an edit just made, by no command of vim's, to the history of its own.
    pub(crate) fn vim_edited(&mut self, cx: &mut Context<Self>) {
        // The editor says that it changed only later.
        self.vim.history.changed = true;
        self.vim_settle(cx);
    }

    /// Enters the visual mode selecting characters, or lines when `line`; leaves it when
    /// already in that one.
    pub fn vim_visual(&mut self, line: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.vim.count = None;
        self.vim.operator = None;
        self.vim_sync(cx);
        let (text, at) = self.vim_at(cx);
        self.vim.visual = match self.vim.visual {
            Some(visual) if visual.line == line && !visual.block => None,
            Some(visual) => Some(Selecting {
                line,
                block: false,
                to_end: false,
                ..visual
            }),
            None => Some(Selecting {
                anchor: at,
                head: at,
                line,
                block: false,
                to_end: false,
            }),
        };
        self.vim_go(&text, at, window, cx);
    }

    /// Enters block visual mode; leaves it when already in it.
    pub fn vim_visual_block(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vim.count = None;
        self.vim.operator = None;
        self.vim_sync(cx);
        let (text, at) = self.vim_at(cx);
        self.vim.visual = match self.vim.visual {
            Some(visual) if visual.block => None,
            Some(visual) => Some(Selecting {
                line: false,
                block: true,
                to_end: false,
                ..visual
            }),
            None => Some(Selecting {
                anchor: at,
                head: at,
                line: false,
                block: true,
                to_end: false,
            }),
        };
        self.vim_go(&text, at, window, cx);
    }

    /// Fills the block of block visual mode, or nothing outside it: on each render, setting
    /// the fills only when they change.
    pub(crate) fn vim_paint_block(&mut self, cx: &mut Context<Self>) {
        let ranges: Vec<std::ops::Range<usize>> = match self.vim.visual {
            Some(visual) if visual.block => {
                let text = self.editor.read(cx).text().to_string();
                vim::block_ranges(&text, visual.anchor, visual.head, visual.to_end)
                    .into_iter()
                    .filter(|r| !r.is_empty())
                    .collect()
            }
            _ => Vec::new(),
        };
        if *self.vim_block_shown() == ranges {
            return;
        }
        let color = gpui::component::ActiveTheme::theme(&**cx).selection;
        let fills = ranges
            .iter()
            .map(|r| {
                gpui::component::input::RangeDecoration::new(r.clone())
                    .with_style(gpui::component::input::RangeDecorationStyle::Fill)
                    .with_color(color)
            })
            .collect();
        self.set_vim_block(ranges, fills, cx);
    }

    /// Fills the last search's matches, while they are highlighted: all of them, or in a large
    /// file those around the rows in view and the cursor's. Called as the view renders, and
    /// sets the fills only when the search, the text, or those rows change.
    pub(crate) fn vim_paint_matches(&mut self, cx: &mut Context<Self>) {
        let typed = (self.vim.trying.as_ref()).filter(|trying| !trying.pattern.is_empty());
        let next = match typed {
            Some(typed) => typed.next.clone(),
            None => self.vim_asked(),
        };
        let search = match typed {
            Some(typed) => Some((typed.pattern.clone(), false)),
            None => (self.vim.highlight && self.vim_on(cx))
                .then_some(self.vim.search.as_ref())
                .flatten()
                .map(|s| (s.pattern.clone(), s.word)),
        };
        let stale = std::mem::take(&mut self.vim.matches_stale);
        let shown = self.vim_matched().clone();
        let Some(search) = search else {
            if shown.is_some() {
                self.set_vim_matches(None, Vec::new(), cx);
            }
            return;
        };
        let editor = self.editor.read(cx);
        let needed = (editor.text().len() > LARGE_TEXT).then(|| {
            let cursor = editor.cursor_position().line as usize;
            let view = editor.visible_row_range().unwrap_or(cursor..cursor + 1);
            view.start.min(cursor)..view.end.max(cursor + 1)
        });
        let covered = |rows: &Option<std::ops::Range<usize>>| match (rows, &needed) {
            (None, None) => true,
            (Some(rows), Some(needed)) => rows.start <= needed.start && needed.end <= rows.end,
            _ => false,
        };
        let same = |m: &Matched| m.search == search && m.next == next && covered(&m.rows);
        if !stale && shown.as_ref().is_some_and(same) {
            return;
        }
        let rows = needed.map(|rows| {
            rows.start.saturating_sub(MATCH_MARGIN)..rows.end.saturating_add(MATCH_MARGIN)
        });
        let ranges = match vim::search_pattern(&search.0, search.1) {
            Ok(Some(pattern)) => {
                let text = editor.text().to_string();
                let line_start = |line: usize| match line {
                    0 => 0,
                    line => {
                        (text.match_indices('\n').nth(line - 1)).map_or(text.len(), |(i, _)| i + 1)
                    }
                };
                let within = match &rows {
                    Some(rows) => line_start(rows.start)..line_start(rows.end),
                    None => 0..text.len(),
                };
                pattern
                    .find_iter(&text[within.clone()])
                    .filter(|found| !found.is_empty())
                    .map(|found| within.start + found.start()..within.start + found.end())
                    .collect()
            }
            _ => Vec::new(),
        };
        self.set_vim_matches(Some(Matched { search, rows, next }), ranges, cx);
    }

    /// The matches filled, for tests.
    pub fn vim_matches(&self, cx: &App) -> Vec<std::ops::Range<usize>> {
        self.vim_match_ranges(cx)
    }

    /// The block's bytes filled, for tests.
    pub fn vim_block_fills(&self) -> Vec<std::ops::Range<usize>> {
        self.vim_block_shown().clone()
    }

    /// Does `operator` to block `visual` of `text`: per line for deleting, changing, copying,
    /// and case; on the block's whole lines for the others.
    fn vim_block_operate(
        &mut self,
        operator: Operator,
        visual: Selecting,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ranges = vim::block_ranges(text, visual.anchor, visual.head, visual.to_end);
        let (Some(first), Some(last)) = (ranges.first().cloned(), ranges.last().cloned()) else {
            return;
        };
        let top_left = first.start;
        let unit = vim::indent_unit(&self.location.path, text);
        let new: Vec<String> = match operator {
            Operator::Yank | Operator::Delete | Operator::Change => {
                let copied: Vec<&str> = ranges.iter().map(|r| &text[r.clone()]).collect();
                self.vim_store_as(
                    &copied.join("\n"),
                    false,
                    true,
                    operator == Operator::Yank,
                    cx,
                );
                if operator == Operator::Yank {
                    self.status = "copied block".into();
                    self.vim_go(text, top_left, window, cx);
                    return;
                }
                vec![String::new(); ranges.len()]
            }
            Operator::Lowercase | Operator::Uppercase | Operator::ToggleCase => ranges
                .iter()
                .map(|r| vim::rewrite(&text[r.clone()], operator, &unit).unwrap_or_default())
                .collect(),
            _ => {
                let range = vim::line_range(text, first.start, last.start, operator);
                self.vim_operate(operator, text, range, true, window, cx);
                return;
            }
        };
        self.editor.update(cx, |state, cx| {
            for (range, new) in ranges.iter().zip(&new).rev() {
                state.set_selected_range_with_direction(range.clone(), false, cx);
                state.replace(new, window, cx);
            }
        });
        let text = self.editor.read(cx).text().to_string();
        if operator == Operator::Change {
            let (line, column) = vim::line_column(&text, top_left);
            let lines = ranges.len();
            self.vim.block_insert = Some(BlockInsert {
                at: top_left,
                len: text.len(),
                lines: (line + 1..line + lines).collect(),
                column,
                pad: false,
                to_end: false,
            });
            self.vim.insert = true;
        }
        let to = match operator {
            Operator::Delete => vim::after_delete(&text, top_left, false),
            _ => top_left,
        };
        self.vim_go(&text, to, window, cx);
    }

    /// `I` and `A` in block visual mode: insert mode before or after the block in its first
    /// line, and on escape what was typed goes in the others. In the other visual modes,
    /// insert mode at the selection's start or after its end.
    pub fn vim_block_insert(&mut self, append: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.vim.count = None;
        self.vim_sync(cx);
        let Some(visual) = self.vim.visual.take() else {
            return;
        };
        if !self.vim_editable(cx) {
            return;
        }
        let text = self.editor.read(cx).text().to_string();
        if !visual.block {
            let range = vim::visual_range(&text, visual.anchor, visual.head, visual.line);
            let to = match append {
                true => range.end,
                false => range.start,
            };
            self.vim.insert = true;
            self.vim_go(&text, to, window, cx);
            return;
        }
        let (a, b) = (
            vim::line_column(&text, visual.anchor),
            vim::line_column(&text, visual.head),
        );
        let (first, last) = (a.0.min(b.0), a.0.max(b.0));
        let to_end = append && visual.to_end;
        let column = match (append, to_end) {
            (true, true) => usize::MAX,
            (true, false) => a.1.max(b.1) + 1,
            (false, _) => a.1.min(b.1),
        };
        let mut at = vim::line_byte(&text, first, column).unwrap_or(text.len());
        let short = column.saturating_sub(vim::line_column(&text, at).1);
        if append && !to_end && short > 0 {
            let fill = " ".repeat(short);
            self.editor.update(cx, |state, cx| {
                state.set_selected_range_with_direction(at..at, false, cx);
                state.replace(&fill, window, cx);
            });
            at += short;
        }
        let text = self.editor.read(cx).text().to_string();
        self.vim.block_insert = Some(BlockInsert {
            at,
            len: text.len(),
            lines: (first + 1..=last).collect(),
            column,
            pad: append,
            to_end,
        });
        self.vim.insert = true;
        self.vim_go(&text, at, window, cx);
    }

    /// On escape from insert mode started on a block: puts what was typed in its first line
    /// in its other lines too, unless it was more than one line.
    fn vim_block_insert_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(block) = self.vim.block_insert.take() else {
            return;
        };
        let text = self.editor.read(cx).text().to_string();
        let Some(added) = text.len().checked_sub(block.len) else {
            return;
        };
        let Some(typed) = text.get(block.at..block.at + added) else {
            return;
        };
        if typed.is_empty() || typed.contains('\n') {
            return;
        }
        let typed = typed.to_owned();
        for &line in block.lines.iter().rev() {
            let text = self.editor.read(cx).text().to_string();
            let Some(at) = vim::line_byte(&text, line, block.column) else {
                continue;
            };
            let short = match block.to_end {
                true => 0,
                false => block.column.saturating_sub(vim::line_column(&text, at).1),
            };
            let new = match (short, block.pad) {
                (0, _) => typed.clone(),
                (_, true) => format!("{}{typed}", " ".repeat(short)),
                (_, false) => continue,
            };
            self.editor.update(cx, |state, cx| {
                state.set_selected_range_with_direction(at..at, false, cx);
                state.replace(&new, window, cx);
            });
        }
        let text = self.editor.read(cx).text().to_string();
        self.vim_go(&text, block.at, window, cx);
    }

    /// In insert mode just entered with `count` before the command: what is typed goes in that
    /// many times, each starting with `line`.
    fn vim_insert_times(&mut self, count: Option<usize>, line: String, cx: &App) {
        let times = count.unwrap_or(1).saturating_sub(1);
        self.vim.insert_times = (times > 0).then(|| {
            let (text, at) = self.vim_at(cx);
            InsertTimes {
                times,
                at,
                text,
                line,
            }
        });
    }

    /// Leaves the cursor's line empty when the key before escape gave it an indentation and there
    /// is nothing else in it, as in vim.
    fn vim_drop_indent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (text, at) = self.vim_at(cx);
        let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
        let blank = text[start..at].chars().all(|c| c == ' ' || c == '\t');
        let ends = matches!(text[at..].chars().next(), None | Some('\n' | '\r'));
        if !self.vim.indented || start == at || !blank || !ends {
            return;
        }
        let edit = vim::Edit {
            range: start..at,
            text: String::new(),
            cursor: start,
        };
        self.vim_edit(edit, true, window, cx);
        // Those that `2o` adds are empty too.
        let insert = self.vim.insert_times.as_mut();
        if let Some(insert) = insert.filter(|insert| insert.at == at) {
            insert.at = start;
            insert.text.replace_range(start..at, "");
            let bare = insert.line.trim_end_matches([' ', '\t']).len();
            insert.line.truncate(bare);
        }
    }

    /// Before `edit` puts a closing bracket where the indentation of the line up to byte `at` was:
    /// the lines that `2o` adds get the bracket's indentation too.
    pub(crate) fn vim_closes_line(&mut self, at: usize, edit: &vim::Edit) {
        let insert = self.vim.insert_times.as_mut();
        let Some(insert) = insert.filter(|insert| insert.at == at && edit.range.end == at) else {
            return;
        };
        let blank = |c| c == ' ' || c == '\t';
        let indent = &edit.text[..edit.text.len() - edit.text.trim_start_matches(blank).len()];
        insert.at = edit.range.start + indent.len();
        insert.text.replace_range(edit.range.clone(), indent);
        if !insert.line.is_empty() {
            insert
                .line
                .truncate(insert.line.trim_end_matches(blank).len());
            insert.line.push_str(indent);
        }
    }

    /// Types what was typed since insert mode was entered with a count again; as in vim, not when
    /// the cursor was moved to another place in it.
    fn vim_insert_times_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(insert) = self.vim.insert_times.take() else {
            return;
        };
        let (text, end) = self.vim_at(cx);
        let (before, after) = insert.text.split_at(insert.at);
        let typed = text
            .strip_prefix(before)
            .and_then(|rest| rest.strip_suffix(after))
            .filter(|typed| insert.at + typed.len() == end);
        let Some(typed) = typed else {
            return;
        };
        let new = format!("{}{typed}", insert.line).repeat(insert.times);
        if new.is_empty() {
            return;
        }
        let edit = vim::Edit {
            range: end..end,
            cursor: end + new.len(),
            text: new,
        };
        self.vim_edit(edit, true, window, cx);
    }

    /// Moves the cursor by `motion`, as many times as the count typed.
    pub fn vim_move(&mut self, motion: Motion, window: &mut Window, cx: &mut Context<Self>) {
        self.vim_sync(cx);
        let count = self.vim.count.take();
        let (text, at) = self.vim_at(cx);
        if let Some((operator, before)) = self.vim.operator.take() {
            let count = both_counts(before, count);
            // As in vim, an operator whose motion fails (`dfz` with no `z`) does nothing.
            if vim::motion_fails(&text, at, motion, count) {
                self.vim_beep(cx);
                return;
            }
            let (range, line) = vim::motion_range(&text, at, motion, count, operator);
            self.vim_operate(operator, &text, range, line, window, cx);
            return;
        }
        let mut to = vim::apply(&text, at, motion, count);
        // A line's start and the like are always there to go to; any other motion that goes nowhere
        // failed.
        let there = matches!(
            motion,
            Motion::LineStart
                | Motion::FirstNonBlank
                | Motion::LineEnd
                | Motion::FileStart
                | Motion::FileEnd
                | Motion::ParagraphForward
                | Motion::ParagraphBack
                | Motion::SentenceForward
                | Motion::SentenceBack
                | Motion::LineOn
                | Motion::Column
        );
        if to == at && !there {
            self.vim_beep(cx);
        }
        // `j` and `k` keep the column they started in, past shorter lines, and `$` the end.
        match motion {
            Motion::Up | Motion::Down => {
                let column = match self.vim.column {
                    Some((column, left)) if left == at => column,
                    _ => vim::line_column(&text, at).1,
                };
                let line = vim::line_column(&text, to).0;
                to = vim::line_place(&text, line, column).unwrap_or(to);
                self.vim.column = Some((column, to));
            }
            Motion::LineEnd => self.vim.column = Some((usize::MAX, to)),
            _ => self.vim.column = None,
        }
        // `$` in block mode reaches each line's end; `j` and `k` keep it, others end it.
        if let Some(visual) = self.vim.visual.as_mut().filter(|v| v.block) {
            match motion {
                Motion::LineEnd => visual.to_end = true,
                Motion::Up | Motion::Down => {}
                _ => visual.to_end = false,
            }
        }
        if motion.is_jump() && to != at {
            let here = self.visited(cx);
            self.remember(here);
        }
        self.vim_go(&text, to, window, cx);
    }

    /// How many rows fit in the view, and how high one is. `None` before the first layout.
    fn vim_rows(&self, cx: &App) -> Option<(usize, f64)> {
        let editor = self.editor.read(cx);
        let height = f64::from(f32::from(editor.line_height()?));
        let view = f64::from(f32::from(editor.input_bounds().size.height));
        (height > 0.).then(|| (((view / height) as usize).max(1), height))
    }

    /// Whether `keystroke`, typed in the editor in `contexts`, is not to do anything, as it is no
    /// command with the keys typed before it, which it ends: the first keys of a sequence, or an
    /// operator that does not go with it. Else gpui would type each of a sequence's keys on its own.
    pub(crate) fn vim_refuses(
        &mut self,
        keystroke: &gpui::Keystroke,
        contexts: &[gpui::KeyContext],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let typed = window.pending_input_keystrokes().unwrap_or_default();
        let waits = self.vim.operator.is_some();
        if !self.vim_normal(cx)
            || self.vim.pending.is_some()
            || keystroke.is_modifier_key()
            || is_escape(keystroke)
            || (typed.is_empty() && !waits)
        {
            return false;
        }
        let mut keys = typed.to_vec();
        keys.push(keystroke.clone());
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        let first = |keys: &[gpui::Keystroke]| {
            let (bindings, more) = keymap.bindings_for_input(keys, contexts);
            (bindings.into_iter().next(), more)
        };
        let refused = match first(&keys) {
            (_, true) => return false,
            // Keys that are a command on their own are done first.
            (None, _) => !(1..keys.len()).any(|n| {
                let command = first(&keys[..n]).0;
                command.is_some_and(|command| !command.action().as_any().is::<WindowCommand>())
            }),
            (Some(binding), _) if !waits || after_operator(binding.action()) => return false,
            // A window's or the editor's own key does what it does, without the operator.
            (Some(binding), _) => binding
                .predicate()
                .is_some_and(|context| context.to_string().contains("Vim")),
        };
        (self.vim.count, self.vim.operator, self.vim.register) = (None, None, None);
        self.vim_beep(cx);
        if refused {
            // Leaving the editor drops the keys that wait for more.
            let editor = gpui::Focusable::focus_handle(self.editor.read(cx), cx);
            window.blur(cx);
            window.focus(&editor, cx);
            self.vim_key_done(cx);
        }
        refused
    }

    /// Has the first keys of a sequence wait for the rest however long it takes, as vim's do, when
    /// they are no command on their own. gpui drops them after a second where text can be typed.
    pub(crate) fn vim_wait(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = gpui::Focusable::focus_handle(self.editor.read(cx), cx);
        if !self.vim_normal(cx) || !editor.is_focused(window) {
            return;
        }
        let Some(typed) = window.pending_input_keystrokes() else {
            return;
        };
        let keymap = cx.key_bindings();
        let (alone, _) = (keymap.borrow()).bindings_for_input(typed, &window.context_stack());
        window.set_pending_input_timeout_paused(&cx.entity(), alone.is_empty(), cx);
    }

    /// Whether an operator waits, which a command that scrolls ends, doing nothing, as in vim.
    fn vim_ends_operator(&mut self, cx: &mut Context<Self>) -> bool {
        let waits = self.vim.operator.take().is_some();
        if waits {
            self.vim.count = None;
            self.vim_beep(cx);
        }
        waits
    }

    /// Scrolls the text and moves the cursor by half the lines in view, or the count typed, down or
    /// up (`ctrl-d`, `ctrl-u`), so the cursor stays where it is in the view. At an end of the file
    /// it goes on where the text can not.
    pub fn vim_half_page(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.vim_ends_operator(cx) {
            return;
        }
        self.vim_sync(cx);
        let rows = self.vim_rows(cx);
        let half = rows.map_or(HALF_PAGE, |(rows, _)| (rows / 2).max(1));
        let lines = self.vim.count.unwrap_or(half);
        self.vim.count = Some(lines);
        let motion = if down { Motion::Down } else { Motion::Up };
        if let Some((rows, height)) = rows {
            let (text, at) = self.vim_at(cx);
            let to = vim::apply(&text, at, motion, Some(lines));
            let last = vim::apply(&text, at, Motion::FileEnd, None);
            self.editor.update(cx, |state, cx| {
                let row = |at| state.display_map().offset_to_display_row(at, false) as f64;
                let by = (row(to) - row(at)) * height;
                // Down only until the last line is in view, though the editor scrolls past it.
                let end = (row(last) + 1. - rows as f64) * height;
                let left = (end + state.scroll_y_f64()).max(0.);
                state.scroll_by_y_f64(-by.min(left), cx);
            });
        }
        self.vim_move(motion, window, cx);
    }

    /// Scrolls the view down or up by the lines in it less two, as many times as the count typed
    /// (`ctrl-f`, `ctrl-b`), and moves the cursor to the first line in view, or to the last on the way
    /// up. At the end of the file it goes to where that line would be had the text scrolled on.
    pub fn vim_page(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.vim_ends_operator(cx) {
            return;
        }
        self.vim_sync(cx);
        let pages = self.vim.count.take().unwrap_or(1).max(1);
        let rows = self.vim_rows(cx);
        let page = rows.map_or(2 * HALF_PAGE, |(rows, _)| rows);
        let by = page.saturating_sub(2).max(1).saturating_mul(pages);
        let Some((_, height)) = rows else {
            self.vim.count = Some(by);
            let motion = if down { Motion::Down } else { Motion::Up };
            return self.vim_move(motion, window, cx);
        };
        let top = |this: &Self, cx: &App| -this.editor.read(cx).scroll_y_f64() / height;
        let was = top(self, cx);
        let wanted = by as f64;
        self.editor.update(cx, |state, cx| {
            let delta = if down { -wanted } else { wanted };
            state.scroll_by_y_f64(delta * height, cx);
        });
        let scrolled = (top(self, cx) - was).abs();
        let Some((first, last)) = self.vim_lines_in_view(cx) else {
            return;
        };
        let line = match down {
            true if scrolled + 0.5 < wanted => {
                let map = self.editor.read(cx).display_map();
                let row = (was.round() as usize).saturating_add(by);
                map.display_row_to_buffer_line(row.min(map.display_row_count() - 1))
            }
            true => first,
            false if scrolled == 0. => return self.vim_beep(cx),
            false => last,
        };
        let (text, at) = self.vim_at(cx);
        let (line, at) = (line.min(last_line(&text)), vim::line_column(&text, at).0);
        let motion = match line.cmp(&at) {
            std::cmp::Ordering::Less => Motion::Up,
            std::cmp::Ordering::Equal if scrolled == 0. => return self.vim_beep(cx),
            std::cmp::Ordering::Equal => return cx.notify(),
            std::cmp::Ordering::Greater => Motion::Down,
        };
        self.vim.count = Some(line.abs_diff(at));
        self.vim_move(motion, window, cx);
    }

    /// Scrolls the view a line down or up, or the count typed, without moving the cursor,
    /// unless it would leave the view: then it moves to the first or last line in view, as vim
    /// does.
    pub fn vim_scroll(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.vim.operator = None;
        let lines = self.vim.count.take().unwrap_or(1).max(1);
        let Some(height) = self.editor.read(cx).line_height() else {
            return;
        };
        let by = f64::from(f32::from(height)) * lines as f64;
        self.editor.update(cx, |state, cx| {
            state.scroll_by_y_f64(if down { -by } else { by }, cx);
        });
        cx.notify();
        self.vim_keep_cursor_in_view(window, cx);
    }

    /// The first and last lines wholly in view, from the scroll offset (applied at once) and
    /// the view's height in the last layout. `None` before the first layout.
    fn vim_lines_in_view(&self, cx: &App) -> Option<(usize, usize)> {
        let editor = self.editor.read(cx);
        let height = f64::from(f32::from(editor.line_height()?));
        let viewport = f64::from(f32::from(editor.input_bounds().size.height));
        let map = editor.display_map();
        let rows = map.display_row_count();
        if rows == 0 || height <= 0.0 {
            return None;
        }
        let top = -editor.scroll_y_f64();
        let first_row = ((top / height).ceil() as usize).min(rows - 1);
        let last_row = (((top + viewport) / height).floor() as usize)
            .saturating_sub(1)
            .clamp(first_row, rows - 1);
        // A line wrapped onto rows above or below the view is not wholly in it.
        let mut first = map.display_row_to_buffer_line(first_row);
        if map.buffer_line_to_display_row(first) < first_row {
            first += 1;
        }
        let mut last = map.display_row_to_buffer_line(last_row);
        let ends_below = map
            .buffer_line_to_display_row_range(last)
            .is_some_and(|range| range.end > last_row + 1);
        if ends_below && last > first {
            last -= 1;
        }
        Some((first, last.max(first)))
    }

    /// Moves the cursor to the first or last line wholly in view when it is out of view.
    fn vim_keep_cursor_in_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((first, last)) = self.vim_lines_in_view(cx) else {
            return;
        };
        let at = self.editor.read(cx).cursor_position().line as usize;
        // Moved as `j` and `k` move, keeping the column.
        let (motion, by) = match at {
            at if at < first => (Motion::Down, first - at),
            at if at > last => (Motion::Up, at - last),
            _ => return,
        };
        self.vim.count = Some(by);
        self.vim_move(motion, window, cx);
    }

    /// Closes or opens folds (`zc zo za zM zR`): the innermost around the cursor, or all of
    /// them. Closing leaves the cursor on the line left showing.
    pub fn vim_fold(&mut self, fold: Fold, window: &mut Window, cx: &mut Context<Self>) {
        self.vim.count = None;
        self.vim.operator = None;
        let editor = self.editor.read(cx);
        let line = editor.cursor_position().line as usize;
        // By first line, so the outermost first.
        let mut around: Vec<usize> = (editor.fold_candidates().iter())
            .filter(|c| c.start_line <= line && line < c.end_line)
            .map(|c| c.start_line)
            .collect();
        around.sort_unstable();
        let start = match fold {
            Fold::CloseAll => around.first(),
            _ => around.last(),
        }
        .copied();
        if start.is_none() && !matches!(fold, Fold::CloseAll | Fold::OpenAll) {
            self.vim_fail("no fold here", cx);
            cx.notify();
            return;
        }
        let closed = self.editor.update(cx, |state, cx| match (fold, start) {
            (Fold::CloseAll, _) => {
                state.fold_all(cx);
                true
            }
            (Fold::OpenAll, _) => {
                state.unfold_all(cx);
                false
            }
            (Fold::Close, Some(start)) => state.set_folded(start, true, cx),
            (Fold::Open, Some(start)) => {
                state.set_folded(start, false, cx);
                false
            }
            // Opening what hides the line after the first says it was closed.
            (Fold::Toggle, Some(start)) => {
                !state.unfold_at(Position::new(start as u32 + 1, 0), cx)
                    && state.set_folded(start, true, cx)
            }
            _ => false,
        });
        if let Some(start) = start.filter(|start| closed && *start != line) {
            let (text, _) = self.vim_at(cx);
            let before: usize = text.split_inclusive('\n').take(start).map(str::len).sum();
            let indent =
                text[before..].len() - text[before..].trim_start_matches([' ', '\t']).len();
            self.vim_go(&text, before + indent, window, cx);
        }
        cx.notify();
    }

    /// Puts the cursor at byte `to` of `text`, the editor's.
    fn vim_go(&mut self, text: &str, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let before = &text[..to.min(text.len())];
        let line = before.matches('\n').count();
        let start = before.rfind('\n').map_or(0, |newline| newline + 1);
        // The editor's columns are in characters.
        let character = before[start..].chars().count();
        let at = Position::new(line as u32, character as u32);
        // A motion or search landing in a closed fold opens it.
        self.editor.update(cx, |state, cx| state.unfold_at(at, cx));
        if let Some(visual) = &mut self.vim.visual {
            visual.head = to;
            let visual = *visual;
            self.follow_lines(cx);
            self.vim.history.last_visual = Some(Selected {
                anchor: vim::line_column(text, visual.anchor),
                head: vim::line_column(text, to),
                line: visual.line,
                block: visual.block,
                to_end: visual.to_end,
            });
        }
        if self.vim.visual.is_some_and(|v| v.block) {
            self.editor.update(cx, |state, cx| {
                state.set_cursor_position(at, window, cx);
                state.focus(window, cx);
            });
        } else if let Some(visual) = self.vim.visual {
            let range = vim::visual_range(text, visual.anchor, to, visual.line);
            let reversed = to < visual.anchor;
            self.editor.update(cx, |state, cx| {
                state.set_selected_range_with_direction(range, reversed, cx);
                // Selecting scrolls to the end that stays, not to the one that moves.
                let shown = scroll_to_show(state, to);
                state.set_scroll_offset(shown, cx);
                state.focus(window, cx);
            });
        } else {
            self.editor
                .update(cx, |state, cx| state.set_cursor_position(at, window, cx));
        }
        cx.notify();
    }

    /// Opens the box to type a search in.
    pub fn vim_search_start(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        // The count stays for once it is entered (`3/foo`), and an operator waiting covers to what
        // it finds (`d/foo`).
        self.vim.typing = Some(forward);
        self.vim.trying = Some(Trying {
            pattern: String::new(),
            next: None,
            said: String::new(),
            from: self.editor.read(cx).scroll_offset().y,
        });
        self.vim_search.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Closes the search box, returning to the text. True when it was open.
    fn vim_search_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let forward = self.vim.typing.take()?;
        self.vim.ex = false;
        self.vim.offered = None;
        if let Some(trying) = self.vim.trying.take() {
            self.vim_scroll_back(trying.from, cx);
        }
        self.editor.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
        Some(forward)
    }

    /// Shows what the search typed so far would go to, and the other matches. The cursor stays
    /// until it is entered.
    fn vim_search_typed(&mut self, cx: &mut Context<Self>) {
        self.vim.offered = None;
        let (Some(forward), Some(from)) = (self.vim.typing, self.vim.trying.as_ref()) else {
            return;
        };
        let from = from.from;
        let typed = self.vim_search.read(cx).value().to_string();
        let mut next = None;
        let said = match vim::search_pattern(&typed, false) {
            Ok(None) => String::new(),
            Err(why) => why,
            Ok(Some(pattern)) => {
                let (text, at) = self.vim_at(cx);
                let count = self.vim.count.unwrap_or(1);
                let to = vim::search_count(&text, at, &pattern, forward, count);
                next = to
                    .and_then(|to| pattern.find_at(&text, to))
                    .map(|found| found.range());
                match &next {
                    Some(next) => {
                        let line = text[..next.start].matches('\n').count();
                        self.vim_show_line(line, cx);
                        let (place, all) = vim::match_place(&text, next.start, &pattern);
                        format!("{place} of {all}")
                    }
                    None => "not found".into(),
                }
            }
        };
        if next.is_none() {
            self.vim_scroll_back(from, cx);
        }
        self.vim.trying = Some(Trying {
            pattern: typed,
            next,
            said,
            from,
        });
        cx.notify();
    }

    /// Scrolls `line` to the middle of the view, unless it is in view.
    fn vim_show_line(&mut self, line: usize, cx: &mut Context<Self>) {
        let in_view = |(first, last)| (first..=last).contains(&line);
        if self.vim_lines_in_view(cx).is_none_or(in_view) {
            return;
        }
        self.editor.update(cx, |state, cx| {
            let Some(height) = state.line_height() else {
                return;
            };
            // In rows, as a wrapped line has several and a closed fold none.
            let row = state.display_map().buffer_line_to_display_row(line);
            let above = (state.input_bounds().size.height - height) / 2.;
            let to = f64::from(f32::from(above)) - row as f64 * f64::from(f32::from(height));
            state.scroll_by_y_f64(to - state.scroll_y_f64(), cx);
        });
    }

    /// Scrolls the view to where it was at `offset`.
    fn vim_scroll_back(&mut self, offset: gpui::Pixels, cx: &mut Context<Self>) {
        self.editor.update(cx, |state, cx| {
            let by = f64::from(f32::from(offset)) - state.scroll_y_f64();
            if by != 0. {
                state.scroll_by_y_f64(by, cx);
            }
        });
    }

    /// Searches for what was typed in the search box; with nothing typed, for the last
    /// search's text.
    fn vim_search_entered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ex = self.vim.ex;
        // What it goes to is in view already.
        self.vim.trying.take_if(|trying| trying.next.is_some());
        let Some(forward) = self.vim_search_close(window, cx) else {
            return;
        };
        let typed = self.vim_search.read(cx).value().to_string();
        cx.global_mut::<Shared>().entered(&typed, ex);
        if ex {
            self.vim_ex(&typed, window, cx);
            return;
        }
        let search = match (typed.is_empty(), &cx.global::<Shared>().search) {
            (false, _) => Search {
                pattern: typed,
                forward,
                word: false,
            },
            (true, Some(last)) => Search {
                forward,
                ..last.clone()
            },
            (true, None) => {
                (self.vim.count, self.vim.operator) = (None, None);
                return self.vim_fail("no search to repeat", cx);
            }
        };
        self.vim_searched(search, cx);
        self.vim_search_again(false, window, cx);
    }

    /// Has `search` be the last one, in every file.
    fn vim_searched(&mut self, search: Search, cx: &mut App) {
        self.vim.search = Some(search.clone());
        cx.global_mut::<Shared>().search = Some(search);
    }

    /// Repeats the last search as many times as the count typed, the other way when
    /// `reverse`. A search is a jump.
    pub fn vim_search_again(&mut self, reverse: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.vim_sync(cx);
        let from = self.vim_at(cx).1;
        self.vim_search_from(from, reverse, window, cx);
    }

    /// The last search and its pattern, which [`CodeView::vim_search_again`] and `gn` look for.
    /// When there is none, says why and ends the operator waiting.
    fn vim_last_search(&mut self, cx: &mut Context<Self>) -> Option<(Search, vim::Pattern)> {
        self.vim.search = cx.global::<Shared>().search.clone();
        let compiled = match &self.vim.search {
            None => Err("no search to repeat".to_owned()),
            Some(search) => vim::search_pattern(&search.pattern, search.word)
                .map(|pattern| pattern.map(|pattern| (search.clone(), pattern)))
                .map_err(|why| format!("bad pattern {}: {why}", search.pattern)),
        };
        self.vim.highlight |= self.vim.search.is_some();
        match compiled {
            Ok(Some(search)) => return Some(search),
            Ok(None) => {}
            Err(why) => self.vim_fail(why, cx),
        }
        self.vim.operator = None;
        cx.notify();
        None
    }

    /// [`CodeView::vim_search_again`], looking from byte `from`.
    fn vim_search_from(
        &mut self,
        from: usize,
        reverse: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.vim.count.take().unwrap_or(1).max(1);
        let Some((search, pattern)) = self.vim_last_search(cx) else {
            return;
        };
        let (text, at) = self.vim_at(cx);
        let forward = search.forward != reverse;
        let found = vim::search_count(&text, from, &pattern, forward, count);
        let Some(to) = found else {
            self.vim.operator = None;
            self.vim_fail(format!("not found: {}", search.pattern), cx);
            cx.notify();
            return;
        };
        let (place, all) = vim::match_place(&text, to, &pattern);
        let around = match (forward, to <= from) {
            (true, true) => ", around the end",
            (false, false) => ", around the start",
            _ => "",
        };
        let sign = if forward { '/' } else { '?' };
        self.status = format!("{sign}{}  {place} of {all}{around}", search.pattern);
        self.vim_jump(&text, at, to, vim::Span::Exclusive, window, cx);
    }

    /// Searches for the word at the cursor, or the next one in its line, as a whole word.
    pub fn vim_search_word(
        &mut self,
        forward: bool,
        whole: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.vim_sync(cx);
        let (text, at) = self.vim_at(cx);
        let Some((start, word)) = vim::word_at(&text, at) else {
            (self.vim.count, self.vim.operator) = (None, None);
            self.vim_fail("no word at the cursor", cx);
            cx.notify();
            return;
        };
        let search = Search {
            pattern: word.to_owned(),
            forward,
            word: whole,
        };
        self.vim_searched(search, cx);
        // From the word's start, so searching backward does not find the word itself.
        self.vim_search_from(start, false, window, cx);
    }

    /// Selects the match of the last search at or after the cursor, or not `forward` at or before
    /// it, or the count's from there; with an operator waiting, operates on it instead. In a visual
    /// mode, moves the selection's end over the next match (`gn`, `gN`).
    pub fn vim_select_match(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.vim_sync(cx);
        let count = self.vim.count.take();
        let Some((search, pattern)) = self.vim_last_search(cx) else {
            return;
        };
        let waiting = self.vim.operator.take();
        let count = both_counts(waiting.and_then(|(_, before)| before), count).unwrap_or(1);
        let (text, at) = self.vim_at(cx);
        if let Some(visual) = self.vim.visual.as_mut() {
            match vim::match_beyond(&text, visual.head, &pattern, forward, count) {
                Some(head) => {
                    (visual.line, visual.block) = (false, false);
                    self.vim_go(&text, head, window, cx);
                }
                None => self.vim_beep(cx),
            }
            return;
        }
        let Some(found) = vim::match_near(&text, at, &pattern, forward, count) else {
            self.vim_fail(format!("not found: {}", search.pattern), cx);
            cx.notify();
            return;
        };
        if let Some((operator, _)) = waiting {
            return self.vim_operate(operator, &text, found, false, window, cx);
        }
        let last = text[found.clone()].char_indices().next_back();
        let last = found.start + last.map_or(0, |(i, _)| i);
        let (anchor, head) = match forward {
            true => (found.start, last),
            false => (last, found.start),
        };
        self.vim.visual = Some(Selecting {
            anchor,
            head,
            line: false,
            block: false,
            to_end: false,
        });
        self.vim_go(&text, head, window, cx);
    }

    /// The search box with its `/` or `?`, while a search is being typed.
    pub(crate) fn vim_search_prompt(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let forward = self.vim.typing?;
        Some(
            gpui::div()
                .flex()
                .items_center()
                .gap_2()
                .child(match (self.vim.ex, forward) {
                    (true, _) => ":",
                    (false, true) => "/",
                    (false, false) => "?",
                })
                .child(
                    gpui::div()
                        .flex_1()
                        .child(Input::new(&self.vim_search).small()),
                )
                .children(self.vim.trying.as_ref().map(|trying| {
                    let muted = gpui::component::ActiveTheme::theme(cx).muted_foreground;
                    gpui::div()
                        .flex_none()
                        .text_sm()
                        .text_color(muted)
                        .child(trying.said.clone())
                })),
        )
    }

    /// The match that `:s` with `c` asks about.
    fn vim_asked(&self) -> Option<std::ops::Range<usize>> {
        match &self.vim.pending {
            Some(Pending::Substitute(asking)) => asking.left.front().map(|m| m.range.clone()),
            _ => None,
        }
    }

    /// What `:s` with `c` asks, while it does.
    pub fn vim_question(&self) -> Option<String> {
        let Some(Pending::Substitute(asking)) = &self.vim.pending else {
            return None;
        };
        let (at, total) = (asking.total - asking.left.len() + 1, asking.total);
        Some(format!(
            "replace with \"{}\"? ({at} of {total})",
            asking.with
        ))
    }

    /// The question of `:s` with `c` and its answers, where its command was typed.
    pub(crate) fn vim_question_prompt(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let muted = gpui::component::ActiveTheme::theme(cx).muted_foreground;
        let answers = "y: yes, n: no, a: all the rest, l: this one, then stop, q: stop";
        let answers = gpui::div().text_sm().text_color(muted).child(answers);
        Some(
            gpui::div()
                .flex()
                .items_center()
                .gap_2()
                .child(gpui::div().min_w_0().truncate().child(self.vim_question()?))
                .child(answers.flex_none()),
        )
    }

    /// Adds `digit` to the count of the next motion.
    pub fn vim_count(&mut self, digit: usize, cx: &mut Context<Self>) {
        let count = self.vim.count.unwrap_or(0) * 10 + digit;
        if count <= MAX_COUNT {
            self.vim.count = Some(count);
        }
        cx.notify();
    }

    /// Enters insert mode, after the cursor's character when `append`. A revision's file is
    /// read-only, so the view stays in normal mode there.
    pub fn vim_insert(&mut self, append: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.vim.count.take();
        self.vim.operator = None;
        self.vim_sync(cx);
        if self.vim.visual.is_some() {
            return;
        }
        if let Some(why) = self.read_only() {
            self.vim_fail(why, cx);
            cx.notify();
            return;
        }
        if append {
            let (text, at) = self.vim_at(cx);
            let after = &text[at.min(text.len())..];
            // Not past a line break, nor the `\r` of a `\r\n` one.
            let next = after.chars().next().filter(|_| !after.starts_with("\r\n"));
            if let Some(c) = next.filter(|c| *c != '\n') {
                self.vim_go(&text, at + c.len_utf8(), window, cx);
            }
        }
        self.vim.insert = true;
        self.vim_insert_times(count, String::new(), cx);
        cx.notify();
    }

    /// Enters replace mode at the cursor (`R`).
    pub fn vim_replace_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let times = self.vim.count.take().unwrap_or(1).saturating_sub(1);
        self.vim_insert(false, window, cx);
        if self.vim.insert {
            self.vim.replacing = Some(Vec::new());
            self.vim.replace_times = (times > 0).then(|| (times, self.vim_at(cx).1));
        }
    }

    /// Leaving replace mode entered with a count, puts what was typed over the characters after it
    /// as many times more.
    fn vim_replace_times_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((times, start)) = self.vim.replace_times.take() else {
            return;
        };
        let (text, at) = self.vim_at(cx);
        // As in insert mode, not when the cursor was moved to another place in it.
        let replaced = self.vim.replacing.as_deref().unwrap_or_default();
        let typed = (text.get(start..at))
            .filter(|typed| !typed.is_empty() && typed_through(&text, start, replaced) == Some(at));
        let Some(typed) = typed else {
            return;
        };
        let new = typed.repeat(times);
        let line = &text[at..text[at..].find('\n').map_or(text.len(), |i| at + i)];
        let line = line.trim_end_matches('\r');
        let over = typed.chars().filter(|c| *c != '\n').count() * times;
        let over: usize = line.chars().take(over).map(char::len_utf8).sum();
        let cursor = at + new.len();
        let edit = vim::Edit {
            range: at..at + over,
            text: new,
            cursor,
        };
        self.vim_edit(edit, true, window, cx);
    }

    /// In replace mode, before `keystroke` types a character: selects the character at the
    /// cursor so the one typed replaces it, keeping it for backspace. At a line's end the
    /// character typed is added.
    pub(crate) fn vim_replace_typed(
        &mut self,
        keystroke: &gpui::Keystroke,
        cx: &mut Context<Self>,
    ) {
        if !self.vim.insert || self.vim.replacing.is_none() || self.vim.pending.is_some() {
            return;
        }
        let typed = keystroke
            .key_char
            .as_deref()
            .filter(|typed| !typed.is_empty() && !typed.chars().any(char::is_control));
        let plain = !keystroke.modifiers.control
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.platform
            && !keystroke.modifiers.function;
        let (text, at) = self.vim_at(cx);
        // Enter adds a line break, as in vim; backspace takes it back with its indent.
        let line_break = keystroke.key == "enter" && keystroke.modifiers == Default::default();
        if line_break {
            if let Some(replaced) = self.vim.replacing.as_mut() {
                replaced.push(Replaced {
                    at,
                    was: None,
                    line_break,
                });
            }
            return;
        }
        if typed.is_none() || !plain {
            return;
        }
        let next = text[at.min(text.len())..]
            .chars()
            .next()
            .filter(|c| *c != '\n');
        if let Some(c) = next {
            self.editor.update(cx, |state, cx| {
                state.set_selected_range_with_direction(at..at + c.len_utf8(), false, cx);
            });
        }
        if let Some(replaced) = self.vim.replacing.as_mut() {
            replaced.push(Replaced {
                at,
                was: next,
                line_break,
            });
        }
    }

    /// Backspace in replace mode: moves back a character, putting back the one replaced
    /// there, or taking away one typed past a line's end. Before what replace mode typed it
    /// only moves back.
    pub fn vim_replace_backspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (text, at) = self.vim_at(cx);
        let Some(before) = text[..at.min(text.len())].chars().next_back() else {
            return;
        };
        let mut start = at - before.len_utf8();
        let last = self.vim.replacing.as_ref().and_then(|r| r.last()).cloned();
        // Only right after what replace mode typed: the cursor moved away forgets it.
        let follows = last.as_ref().is_some_and(|last| match last.line_break {
            true => {
                let typed = text.get(last.at..at).unwrap_or_default();
                typed.starts_with('\n') && typed[1..].chars().all(|c| c == ' ' || c == '\t')
            }
            false => last.at == start,
        });
        let new = match last.filter(|_| follows) {
            None => {
                if let Some(replaced) = self.vim.replacing.as_mut() {
                    replaced.clear();
                }
                self.vim_go(&text, start, window, cx);
                return;
            }
            Some(last) => {
                if let Some(replaced) = self.vim.replacing.as_mut() {
                    replaced.pop();
                }
                start = last.at;
                last.was.map(String::from).unwrap_or_default()
            }
        };
        self.editor.update(cx, |state, cx| {
            state.set_selected_range_with_direction(start..at, false, cx);
            state.replace(&new, window, cx);
        });
        let text = self.editor.read(cx).text().to_string();
        self.vim_go(&text, start, window, cx);
    }

    /// Moves the cursor to the selection's other end, in a visual mode.
    pub fn vim_swap_ends(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vim.count = None;
        self.vim.operator = None;
        self.vim_sync(cx);
        let Some(visual) = self.vim.visual.as_mut() else {
            return;
        };
        let head = std::mem::replace(&mut visual.head, visual.anchor);
        visual.anchor = head;
        let (text, at) = self.vim_at(cx);
        self.vim_go(&text, at, window, cx);
    }

    /// Copies the selection to the clipboard and leaves the visual mode, or outside one
    /// copies the cursor's line and the count's lines after it.
    pub fn vim_yank(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vim_sync(cx);
        if let Some(visual) = self.vim.visual {
            return self.vim_operate_visual(Operator::Yank, visual, window, cx);
        }
        self.vim.operator = None;
        let count = self.vim.count.take().unwrap_or(1).max(1);
        let (text, at) = self.vim_at(cx);
        let last = match count {
            1 => at,
            count => vim::apply(&text, at, Motion::Down, Some(count - 1)),
        };
        let range = vim::line_range(&text, at, last, Operator::Yank);
        self.vim_operate(Operator::Yank, &text, range, true, window, cx);
    }

    /// Starts `operator`: in a visual mode on the selection, after the same operator on the
    /// cursor's line and the count's lines after it, otherwise on the motion typed next. A
    /// revision's file is read-only.
    pub fn vim_operator(
        &mut self,
        operator: Operator,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.vim_sync(cx);
        if let Some(visual) = self.vim.visual {
            return self.vim_operate_visual(operator, visual, window, cx);
        }
        let count = self.vim.count.take();
        let waiting = self.vim.operator.take();
        if let Some(why) = self.read_only().filter(|_| operator.edits()) {
            self.vim_fail(why, cx);
            cx.notify();
            return;
        }
        let (text, at) = self.vim_at(cx);
        match waiting {
            // `dd` and `cc`: the lines.
            Some((waiting, before)) if waiting == operator => {
                let lines = before
                    .unwrap_or(1)
                    .max(1)
                    .saturating_mul(count.unwrap_or(1).max(1));
                let last = match lines {
                    1 => at,
                    lines => vim::apply(&text, at, Motion::Down, Some(lines - 1)),
                };
                let range = vim::line_range(&text, at, last, operator);
                self.vim_operate(operator, &text, range, true, window, cx);
            }
            // Another operator cancels the waiting one, as in vim.
            Some(_) => cx.notify(),
            None => {
                self.vim.operator = Some((operator, count));
                cx.notify();
            }
        }
    }

    /// Does `operator` to `visual`, a visual mode's selection, and leaves the mode.
    fn vim_operate_visual(
        &mut self,
        operator: Operator,
        visual: Selecting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // How many levels to indent by, of the others nothing.
        let times = match (self.vim.count.take(), operator) {
            (Some(count), Operator::Indent | Operator::Outdent) => count.min(MAX_LEVELS),
            _ => 1,
        };
        self.vim.operator = None;
        self.vim.visual = None;
        if let Some(why) = self.read_only().filter(|_| operator.edits()) {
            self.vim_fail(why, cx);
            cx.notify();
            return;
        }
        let text = self.editor.read(cx).text().to_string();
        if visual.block {
            return self.vim_block_operate(operator, visual, &text, window, cx);
        }
        let range = match visual.line {
            true => vim::line_range(&text, visual.anchor, visual.head, operator),
            false => vim::visual_range(&text, visual.anchor, visual.head, false),
        };
        let start = range.start;
        self.vim_operate_times((operator, times), &text, range, visual.line, window, cx);
        // Copying goes to the start, of lines to the first one's.
        if operator == Operator::Yank {
            self.vim_go(&text, start, window, cx);
        }
    }

    /// In a visual mode, does `operator` to the lines selected, or in block visual mode to what
    /// `block` says (`D C X Y S R`). False outside one.
    fn vim_operate_lines(
        &mut self,
        operator: Operator,
        block: InBlock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.vim_sync(cx);
        let Some(mut visual) = self.vim.visual else {
            return false;
        };
        match (visual.block, block) {
            (true, InBlock::ToEnd) => visual.to_end = true,
            (true, InBlock::Block) => {}
            _ => (visual.line, visual.block) = (true, false),
        }
        self.vim_operate_visual(operator, visual, window, cx);
        true
    }

    /// Does `operator` to `range` of `text`, the editor's, whole lines when `line` (and always
    /// for indenting): copies what it removes or yanks to the clipboard, rewrites the text for
    /// the case and indenting operators, and for [`Operator::Change`] enters insert mode.
    fn vim_operate(
        &mut self,
        operator: Operator,
        text: &str,
        range: std::ops::Range<usize>,
        line: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.vim_operate_times((operator, 1), text, range, line, window, cx);
    }

    /// [`CodeView::vim_operate`], indenting by `times` levels.
    fn vim_operate_times(
        &mut self,
        (operator, times): (Operator, usize),
        text: &str,
        mut range: std::ops::Range<usize>,
        mut line: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if operator.linewise() && !line {
            let last = range.end.saturating_sub(1).max(range.start);
            range = vim::visual_range(text, range.start, last, true);
            line = true;
        }
        match operator {
            Operator::Delete | Operator::Change => {}
            Operator::Yank => {
                let copied = &text[range.clone()];
                if !copied.is_empty() {
                    self.vim_store(copied, line, true, cx);
                }
                self.status = match copied.lines().count() {
                    0 | 1 => "copied".into(),
                    lines => format!("copied {lines} lines"),
                };
                // To the start of what was copied: for lines, the first line in the cursor's column
                // (`yk`), so `yy` and `yj` leave it.
                let at = self.vim_at(cx).1;
                let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
                let to = match (line, range.start < line_start) {
                    (true, true) => {
                        let up = text[range.start..line_start].matches('\n').count();
                        vim::apply(text, at, Motion::Up, Some(up))
                    }
                    (true, false) => at,
                    (false, _) => range.start,
                };
                self.vim_go(text, to, window, cx);
                return;
            }
            _ => {
                let unit = vim::indent_unit(&self.location.path, text);
                let covered = &text[range.clone()];
                let new = match operator {
                    Operator::Comment => match self.comments_with(cx) {
                        Some(style) => detente_core::lines::toggle_comment(covered, style),
                        None => return,
                    },
                    Operator::Reindent => vim::reindent(text, range.clone(), &unit),
                    _ => (0..times.max(1)).fold(covered.to_owned(), |new, _| {
                        vim::rewrite(&new, operator, &unit).unwrap_or_default()
                    }),
                };
                if new != covered {
                    let range = range.clone();
                    self.editor.update(cx, |state, cx| {
                        state.set_selected_range_with_direction(range, false, cx);
                        state.replace(&new, window, cx);
                    });
                }
                let text = self.editor.read(cx).text().to_string();
                let to = match line {
                    true => vim::apply(&text, range.start, Motion::FirstNonBlank, None),
                    false => range.start,
                };
                self.vim_go(&text, to, window, cx);
                return;
            }
        }
        let removed = &text[range.clone()];
        if !removed.is_empty() {
            self.vim_store(removed, line, false, cx);
        }
        // Changing lines keeps the first one's indentation (`cc`, `S`, `Vc`), as with vim's
        // 'autoindent'.
        if operator == Operator::Change && line {
            let indent = removed.len() - removed.trim_start_matches([' ', '\t']).len();
            range.start += indent;
        }
        let start = range.start;
        self.editor.update(cx, |state, cx| {
            state.set_selected_range_with_direction(range, false, cx);
            state.replace("", window, cx);
        });
        let text = self.editor.read(cx).text().to_string();
        let to = match operator {
            Operator::Change => {
                self.vim.insert = true;
                start
            }
            _ => vim::after_delete(&text, start, line),
        };
        self.vim_go(&text, to, window, cx);
    }

    /// Takes text object `object` (`iw`, `a(`, ...): the operator waiting does its work on it,
    /// or a visual mode selects it.
    pub fn vim_object(
        &mut self,
        object: vim::Object,
        around: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.vim_sync(cx);
        let count = self.vim.count.take();
        let (text, at) = self.vim_at(cx);
        let waiting = self.vim.operator.take();
        let count = both_counts(waiting.and_then(|(_, before)| before), count);
        if let Some(visual) = self.vim.visual.as_mut() {
            let selected = (visual.anchor, visual.head);
            match vim::select_object(&text, selected, object, around, count) {
                Some((anchor, head)) => {
                    visual.anchor = anchor;
                    visual.line = object.linewise();
                    self.vim_go(&text, head, window, cx);
                }
                None => self.vim_beep(cx),
            }
            return;
        }
        let Some((operator, _)) = waiting else {
            return;
        };
        let Some(range) = vim::object_range(&text, at, object, around, count) else {
            self.vim_beep(cx);
            return;
        };
        // An inner block of whole lines is taken as lines, as vim's exclusive rule makes it.
        let line = match object {
            vim::Object::Pair(..) => !around && vim::whole_lines_in(&text, &range),
            vim::Object::Word | vim::Object::BigWord => {
                operator == Operator::Delete && vim::takes_lines(&text, &range)
            }
            _ => object.linewise(),
        };
        let range = match line {
            true => {
                let last = vim::last_in(&text, object, &range);
                vim::line_range(&text, range.start, last, operator)
            }
            false => range,
        };
        self.vim_operate(operator, &text, range, line, window, cx);
    }

    /// In insert mode, indents the cursor's line by a level, or takes one away, with the cursor on
    /// the character it was on (`ctrl-t`, `ctrl-d`).
    pub fn vim_indent_line(&mut self, more: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (text, at) = self.vim_at(cx);
        let unit = match self.tabs.hard_tabs {
            true => "\t".to_owned(),
            false => " ".repeat(self.tabs.tab_size),
        };
        if let Some(edit) = vim::shift_line(&text, at, &unit, more) {
            self.vim_edit(edit, true, window, cx);
        }
    }

    /// Swaps the case of the cursor's character and the count's after it in the line, moving
    /// past them (`~`).
    pub fn vim_toggle_case(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vim.operator = None;
        let count = self.vim.count.take();
        if let Some(why) = self.read_only() {
            self.vim_fail(why, cx);
            cx.notify();
            return;
        }
        let (text, at) = self.vim_at(cx);
        let (range, _) = vim::motion_range(&text, at, Motion::Right, count, Operator::ToggleCase);
        if range.is_empty() {
            return self.vim_beep(cx);
        }
        let covered = &text[range.clone()];
        let new = vim::rewrite(covered, Operator::ToggleCase, "").unwrap_or_default();
        let end = range.start + new.len();
        if new != covered {
            self.editor.update(cx, |state, cx| {
                state.set_selected_range_with_direction(range, false, cx);
                state.replace(&new, window, cx);
            });
        }
        let text = self.editor.read(cx).text().to_string();
        self.vim_go(&text, vim::after_delete(&text, end, false), window, cx);
    }

    /// Keeps `text`, whole lines when `linewise`, in the register typed with `"` (appending to
    /// it for a capital letter) and in the unnamed one, and copies it to the clipboard. A yank
    /// also sets register `0`. The register `_` keeps nothing.
    fn vim_store(&mut self, text: &str, linewise: bool, yank: bool, cx: &mut Context<Self>) {
        self.vim_store_as(text, linewise, false, yank, cx);
    }

    /// `vim_store`, of a block when `block`.
    fn vim_store_as(
        &mut self,
        text: &str,
        linewise: bool,
        block: bool,
        yank: bool,
        cx: &mut Context<Self>,
    ) {
        let name = self.vim.register.take();
        if name == Some('_') {
            return;
        }
        let lines;
        let text = match linewise && !block {
            true => {
                lines = vim::whole_lines(text);
                lines.as_str()
            }
            false => text,
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_owned()));
        let mut kept = Register {
            text: text.to_owned(),
            linewise,
            block,
        };
        let registers = &mut cx.global_mut::<Shared>().registers;
        if let Some(name) = name.filter(char::is_ascii_alphabetic) {
            let key = name.to_ascii_lowercase();
            if name.is_ascii_uppercase()
                && let Some(old) = registers.get(&key)
            {
                let mut joined = old.text.clone();
                if !old.linewise && linewise && !joined.ends_with('\n') {
                    joined.push('\n');
                }
                joined.push_str(text);
                kept = Register {
                    text: joined,
                    linewise: old.linewise || linewise,
                    block: false,
                };
            }
            registers.insert(key, kept.clone());
        }
        if yank {
            registers.insert('0', kept.clone());
        }
        registers.insert('"', kept);
    }

    /// What register `name` (the unnamed one for `None`) holds. The unnamed register reads
    /// the clipboard when something else put text there since, and `+` and `*` always do.
    fn vim_register(&self, name: Option<char>, cx: &App) -> Option<Register> {
        let clipboard = || {
            let text = cx.read_from_clipboard()?.text()?;
            Some(Register {
                linewise: text.ends_with('\n'),
                text,
                block: false,
            })
        };
        let registers = &cx.global::<Shared>().registers;
        match name.map(|n| n.to_ascii_lowercase()) {
            Some('+' | '*') => clipboard(),
            None | Some('"') => {
                let own = registers.get(&'"');
                match clipboard() {
                    Some(outside) if own.is_none_or(|own| own.text != outside.text) => {
                        Some(outside)
                    }
                    _ => own.cloned(),
                }
            }
            Some(name) => registers.get(&name).cloned(),
        }
    }

    /// Types the text of register `name` at the cursor, in replace mode over the characters there.
    fn vim_insert_register(&mut self, name: char, window: &mut Window, cx: &mut Context<Self>) {
        let Some(register) = self.vim_register(Some(name), cx) else {
            return self.vim_fail(format!("register {name} is empty"), cx);
        };
        let new = register.text;
        let mut range = self.editor.read(cx).selected_range();
        if let Some(mut replaced) = self.vim.replacing.take() {
            let (text, at) = self.vim_at(cx);
            let mut over = text[at..].chars().take_while(|c| *c != '\n');
            range = at..at;
            let typed = new.char_indices().map(|(i, c)| {
                let line_break = c == '\n';
                let was = if line_break { None } else { over.next() };
                range.end += was.map_or(0, char::len_utf8);
                Replaced {
                    at: at + i,
                    was,
                    line_break,
                }
            });
            replaced.extend(typed);
            self.vim.replacing = Some(replaced);
        }
        self.editor.update(cx, |state, cx| {
            state.set_selected_range_with_direction(range, false, cx);
            state.replace(&new, window, cx);
        });
    }

    /// Puts a register's text (`p`, or `P` when `before`): see [`vim::paste`]. In a visual mode
    /// it replaces the selection, which the register then holds.
    pub fn vim_put(&mut self, before: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.vim_put_as(before, false, window, cx);
    }

    /// `vim_put`, with the cursor just after the text put when `moving` (`gp`, `gP`).
    pub fn vim_put_as(
        &mut self,
        before: bool,
        moving: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.vim_sync(cx);
        let count = self.vim.count.take().unwrap_or(1).max(1);
        let name = self.vim.register.take();
        if let Some(why) = self.read_only() {
            self.vim.visual = None;
            self.vim_fail(why, cx);
            cx.notify();
            return;
        }
        let Some(register) = self.vim_register(name, cx) else {
            self.vim.visual = None;
            self.vim_fail(
                match name {
                    Some(name) => format!("register {name} is empty"),
                    None => "nothing to put".into(),
                },
                cx,
            );
            cx.notify();
            return;
        };
        let (mut text, mut at) = self.vim_at(cx);
        // `P` over a selection leaves the register as it was.
        let keep = before;
        let mut before = before;
        // A block outside visual mode goes down a column, one change.
        if register.block && self.vim.visual.is_none() {
            let (edits, cursor) = vim::paste_block(&text, at, &register.text, before, count);
            self.editor.update(cx, |state, cx| {
                for (pos, new) in edits.iter().rev() {
                    state.set_selected_range_with_direction(*pos..*pos, false, cx);
                    state.replace(new, window, cx);
                }
            });
            let text = self.editor.read(cx).text().to_string();
            let cursor = match moving {
                true => vim::block_end(&text, cursor, &register.text, count),
                false => cursor,
            };
            self.vim_go(&text, cursor, window, cx);
            return;
        }
        // Over a block: a one-line register goes in place of each line's part, anything else
        // in place of the block, as a block.
        if let Some(visual) = self.vim.visual.take_if(|visual| visual.block) {
            let ranges = vim::block_ranges(&text, visual.anchor, visual.head, visual.to_end);
            let Some(top_left) = ranges.first().map(|range| range.start) else {
                return;
            };
            let copied: Vec<&str> = ranges.iter().map(|range| &text[range.clone()]).collect();
            let each = !register.linewise && !register.block && !register.text.contains('\n');
            let new = match each {
                true => register.text.repeat(count),
                false => String::new(),
            };
            self.vim.register = None;
            if !keep {
                self.vim_store_as(&copied.join("\n"), false, true, false, cx);
            }
            self.editor.update(cx, |state, cx| {
                for range in ranges.iter().rev() {
                    state.set_selected_range_with_direction(range.clone(), false, cx);
                    state.replace(&new, window, cx);
                }
            });
            let mut text = self.editor.read(cx).text().to_string();
            let mut cursor = top_left;
            if !each {
                let block = register.text.strip_suffix('\n').unwrap_or(&register.text);
                let (edits, at) = vim::paste_block(&text, top_left, block, true, count);
                self.editor.update(cx, |state, cx| {
                    for (pos, new) in edits.iter().rev() {
                        state.set_selected_range_with_direction(*pos..*pos, false, cx);
                        state.replace(new, window, cx);
                    }
                });
                text = self.editor.read(cx).text().to_string();
                cursor = match moving {
                    true => vim::block_end(&text, at, block, count),
                    false => at,
                };
            }
            self.vim_go(&text, cursor, window, cx);
            return;
        }
        let (mut putting, mut linewise) = (register.text.clone(), register.linewise);
        if let Some(visual) = self.vim.visual.take() {
            let range = match visual.line {
                true => vim::line_range(&text, visual.anchor, visual.head, Operator::Delete),
                false => vim::visual_range(&text, visual.anchor, visual.head, false),
            };
            self.vim.register = None;
            if !keep {
                self.vim_store(&text[range.clone()], visual.line, false, cx);
            }
            let start = range.start;
            self.editor.update(cx, |state, cx| {
                state.set_selected_range_with_direction(range, false, cx);
                state.replace("", window, cx);
            });
            text = self.editor.read(cx).text().to_string();
            if !visual.line && register.linewise {
                // Lines put in place of characters go between the line's two parts.
                let new = format!("\n{}", register.text.repeat(count));
                self.editor.update(cx, |state, cx| {
                    state.set_selected_range_with_direction(start..start, false, cx);
                    state.replace(&new, window, cx);
                });
                let text = self.editor.read(cx).text().to_string();
                let cursor = match moving {
                    true => start + new.len(),
                    false => vim::apply(&text, start + 1, Motion::FirstNonBlank, None),
                };
                self.vim_go(&text, cursor, window, cx);
                return;
            }
            if visual.line && !register.linewise {
                // Characters put in place of lines are a line.
                putting.push('\n');
                linewise = true;
            }
            // Where the selection was: before what follows it, or after the last line.
            (at, before) = match start >= text.len() && start > 0 {
                true => (
                    vim::apply(&text, text.len() - 1, Motion::LineStart, None),
                    false,
                ),
                false => (start, true),
            };
        }
        let put = vim::paste(&text, at, &putting, linewise, before, count);
        self.editor.update(cx, |state, cx| {
            state.set_selected_range_with_direction(put.at..put.at, false, cx);
            state.replace(&put.text, window, cx);
        });
        let text = self.editor.read(cx).text().to_string();
        let cursor = match moving {
            true => put.at + put.text.len(),
            false => put.cursor,
        };
        self.vim_go(&text, cursor, window, cx);
    }

    /// Waits for the letter of the register `"` is for, keeping the count typed before it.
    pub fn vim_pend_register(&mut self, cx: &mut Context<Self>) {
        self.vim.pending = Some(Pending::Register);
        cx.notify();
    }

    /// Waits for the letter of the mark `pending` is for.
    pub fn vim_pend(&mut self, pending: Pending, cx: &mut Context<Self>) {
        self.vim.count = None;
        // Going to a mark is a motion an operator covers to; setting one is not.
        if pending == Pending::SetMark {
            self.vim.operator = None;
        }
        self.vim.pending = Some(pending);
        cx.notify();
    }

    /// Takes `key` as the letter the pending command waits for. False when none waits.
    pub fn vim_pending_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pending) = self.vim.pending.take() else {
            return false;
        };
        cx.notify();
        if let Pending::Substitute(asking) = pending {
            self.vim_answer(*asking, key, window, cx);
            return true;
        }
        let mut chars = key.chars();
        if matches!(pending, Pending::Record | Pending::Play(_)) {
            let name = match (chars.next(), chars.next()) {
                (Some(name), None) if name.is_ascii_alphanumeric() || name == '@' => name,
                _ => {
                    self.vim_fail(format!("not a register: {key}"), cx);
                    return true;
                }
            };
            match pending {
                Pending::Play(count) => self.vim_play_macro(name, count, window, cx),
                _ if name == '@' => self.vim_fail("not a register: @", cx),
                _ => {
                    cx.global_mut::<Shared>().recording = Some((name, Vec::new()));
                    self.status.clear();
                }
            }
            return true;
        }
        if let Pending::Find(forward, till, count) = pending {
            match (chars.next(), chars.next()) {
                (Some(target), None) => {
                    self.vim.find = Some((target, forward, till));
                    self.vim.count = count;
                    let again = false;
                    self.vim_move(
                        Motion::Find {
                            target,
                            forward,
                            till,
                            again,
                        },
                        window,
                        cx,
                    );
                }
                _ => {
                    self.vim.operator = None;
                    self.vim_fail(format!("not a character: {key}"), cx);
                }
            }
            return true;
        }
        if let Pending::Replace(count) = pending {
            match (chars.next(), chars.next()) {
                (Some(with), None) => self.vim_replace(with, count, window, cx),
                _ => self.vim_fail(format!("not a character: {key}"), cx),
            }
            return true;
        }
        if matches!(pending, Pending::Register | Pending::InsertRegister) {
            match (chars.next(), chars.next()) {
                (Some(name), None)
                    if name.is_ascii_alphanumeric() || ['"', '+', '*', '_'].contains(&name) =>
                {
                    match pending {
                        Pending::Register => self.vim.register = Some(name),
                        _ if self.vim.typing.is_some() => match self.vim_register(Some(name), cx) {
                            Some(register) => self.vim_box_put(&register.text, window, cx),
                            None => self.vim_beep(cx),
                        },
                        _ => self.vim_insert_register(name, window, cx),
                    }
                }
                _ => self.vim_fail(format!("not a register: {key}"), cx),
            }
            return true;
        }
        let jump = pending != Pending::SetMark && matches!(key, "'" | "`");
        let known = |c: &char| c.is_alphabetic() || jump;
        let (Some(mark), None) = (chars.next().filter(known), chars.next()) else {
            self.vim_fail(format!("not a mark: {key}"), cx);
            return true;
        };
        self.vim_sync(cx);
        let (text, at) = self.vim_at(cx);
        if pending == Pending::SetMark {
            let before = &text[..at.min(text.len())];
            let start = before.rfind('\n').map_or(0, |newline| newline + 1);
            let here = Location {
                path: self.location.path.clone(),
                line: before.matches('\n').count(),
                column: before[start..].chars().count(),
            };
            self.status = format!("mark {mark}: {}:{}", here.path.display(), here.line + 1);
            self.vim.marks.insert(self.mark_key(mark), here.clone());
            if mark.is_ascii_uppercase() {
                let set = SetMarkOf {
                    at: here,
                    by: cx.weak_entity(),
                    editor: self.editor.entity_id(),
                };
                let key = (self.repo().root().to_path_buf(), mark);
                cx.default_global::<Shared>().marks.insert(key, set);
            }
            return true;
        }
        let to = match jump {
            // Where the last jump in the file was made from, which going there is one of.
            true => (self.back.iter().rev().map(|place| &place.at))
                .find(|at| at.path == self.location.path),
            false => self.marked(mark, cx),
        };
        let Some(to) = to.cloned() else {
            self.vim_fail(format!("mark {mark} is not set"), cx);
            return true;
        };
        // A mark is a jump. One in another file shows that file.
        if to.path != self.location.path {
            self.navigate(to, window, cx);
            self.vim.operator = None;
            if pending == Pending::MarkLine {
                self.vim_move(Motion::FirstNonBlank, window, cx);
            }
            return true;
        }
        let line = text
            .split_inclusive('\n')
            .take(to.line)
            .map(str::len)
            .sum::<usize>();
        let line = line.min(text.len());
        let mut column = to.column;
        let within = text[line..]
            .chars()
            .take_while(|c| {
                let fits = *c != '\n' && column >= 1;
                column = column.saturating_sub(1);
                fits
            })
            .map(char::len_utf8)
            .sum::<usize>();
        let (to, span) = match pending {
            Pending::MarkLine => (
                vim::apply(&text, line, Motion::FirstNonBlank, None),
                vim::Span::Lines,
            ),
            _ => (line + within, vim::Span::Exclusive),
        };
        self.vim_jump(&text, at, to, span, window, cx);
        true
    }

    /// Goes from byte `at` of `text` to byte `to`, a jump; with an operator waiting, operates
    /// on what `span` covers between them instead.
    fn vim_jump(
        &mut self,
        text: &str,
        at: usize,
        to: usize,
        span: vim::Span,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((operator, _)) = self.vim.operator.take() {
            let (range, line) = vim::span_range(text, at, to, span, operator);
            self.vim_operate(operator, text, range, line, window, cx);
            return;
        }
        if to != at {
            let here = self.visited(cx);
            self.remember(here);
        }
        self.vim_go(text, to, window, cx);
    }

    /// Waits for the character of `f F t T`, keeping the count and any operator waiting.
    pub fn vim_find_start(&mut self, forward: bool, till: bool, cx: &mut Context<Self>) {
        let count = self.vim.count.take();
        self.vim.pending = Some(Pending::Find(forward, till, count));
        cx.notify();
    }

    /// Repeats the last `f F t T`, the other way when `reverse` (`;` `,`).
    pub fn vim_find_again(&mut self, reverse: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((target, forward, till)) = self.vim.find else {
            self.vim.count = None;
            self.vim.operator = None;
            self.vim_fail("no f, F, t, or T to repeat", cx);
            cx.notify();
            return;
        };
        let motion = Motion::Find {
            target,
            forward: forward != reverse,
            till,
            again: true,
        };
        self.vim_move(motion, window, cx);
    }

    /// Goes to the first line in view (`H`, the count's from it), the middle one (`M`), or the
    /// last (`L`, the count's before it), at its first character that is not blank.
    pub fn vim_screen_line(
        &mut self,
        place: std::cmp::Ordering,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.vim_sync(cx);
        let count = self.vim.count.take().unwrap_or(1).max(1) - 1;
        let Some((first, last)) = self.vim_lines_in_view(cx) else {
            self.vim.operator = None;
            return;
        };
        let line = match place {
            std::cmp::Ordering::Less => (first + count).min(last),
            std::cmp::Ordering::Equal => first + (last - first) / 2,
            std::cmp::Ordering::Greater => last.saturating_sub(count).max(first),
        };
        let (text, at) = self.vim_at(cx);
        let to = vim::apply(&text, at, Motion::FileStart, Some(line + 1));
        self.vim_jump(&text, at, to, vim::Span::Lines, window, cx);
    }

    /// Scrolls the cursor's line to the top of the view (`zt`), its middle (`zz`), or its
    /// bottom (`zb`), leaving the cursor where it is.
    pub fn vim_scroll_cursor(&mut self, place: std::cmp::Ordering, cx: &mut Context<Self>) {
        self.vim.count = None;
        self.vim.operator = None;
        let Some((first, last)) = self.vim_lines_in_view(cx) else {
            return;
        };
        let Some(height) = self.editor.read(cx).line_height() else {
            return;
        };
        let at = self.editor.read(cx).cursor_position().line as isize;
        let target = match place {
            std::cmp::Ordering::Less => first,
            std::cmp::Ordering::Equal => first + (last - first) / 2,
            std::cmp::Ordering::Greater => last,
        } as isize;
        // Lines down to scroll: the cursor's line goes up the view by as many.
        let by = f64::from(f32::from(height)) * (at - target) as f64;
        self.editor
            .update(cx, |state, cx| state.scroll_by_y_f64(-by, cx));
        cx.notify();
    }

    /// Selects the last visual selection again (`gv`).
    pub fn vim_reselect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vim.count = None;
        let Some(last) = self.vim.history.last_visual else {
            self.vim_fail("no visual selection to select again", cx);
            cx.notify();
            return;
        };
        let text = self.editor.read(cx).text().to_string();
        let head = spot_byte(&text, last.head);
        self.vim.visual = Some(Selecting {
            anchor: spot_byte(&text, last.anchor),
            head,
            line: last.line,
            block: last.block,
            to_end: last.to_end,
        });
        self.vim_go(&text, head, window, cx);
    }

    /// What the status line says while a macro is recorded.
    pub fn vim_recording(&self, cx: &App) -> Option<String> {
        let shared = cx.try_global::<Shared>().filter(|_| self.vim_on(cx))?;
        let (name, _) = shared.recording.as_ref()?;
        Some(format!("recording @{name}"))
    }

    /// Starts recording a macro, waiting for its register; while one is recorded, stops (`q`).
    pub fn vim_record_macro(&mut self, cx: &mut Context<Self>) {
        self.vim.count = None;
        match cx.global_mut::<Shared>().recording.take() {
            Some((name, mut keys)) => {
                // Without the `q` that stops it.
                keys.pop();
                self.status = format!("recorded @{name}");
                cx.global_mut::<Shared>().macros.insert(name, keys);
                cx.notify();
            }
            None => self.vim_pend(Pending::Record, cx),
        }
    }

    /// Adds `keystroke` to the macro being recorded, unless `@` or `.` types it: they type it again
    /// when the macro is played.
    pub(crate) fn vim_macro_key(&mut self, keystroke: &gpui::Keystroke, cx: &mut App) {
        let shared = cx.global_mut::<Shared>();
        if !shared.playing()
            && let Some((_, keys)) = &mut shared.recording
        {
            keys.push(keystroke.clone());
        }
    }

    /// Types the keys of macro `name` (`@` for the last one played), `count` times.
    pub fn vim_play_macro(
        &mut self,
        name: char,
        count: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = match (name, cx.global::<Shared>().last_macro) {
            ('@', Some(last)) => last,
            ('@', None) => {
                self.vim_fail("no macro played yet", cx);
                return;
            }
            (name, _) => name,
        };
        let Some(keys) = cx.global::<Shared>().macros.get(&name).cloned() else {
            self.vim_fail(format!("no macro in @{name}"), cx);
            return;
        };
        cx.global_mut::<Shared>().last_macro = Some(name);
        self.vim_type(keys, count.unwrap_or(1).max(1), false, window, cx);
    }

    /// Types `keys` `times` times after this one, before what is left of those being typed.
    fn vim_type(
        &mut self,
        keys: Vec<gpui::Keystroke>,
        times: usize,
        repeat: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if keys.is_empty() {
            return;
        }
        let shared = cx.global_mut::<Shared>();
        let playing = shared.playing();
        if !playing {
            shared.played.clear();
        }
        let depth = shared.played.last().map_or(1, |outer| outer.depth + 1);
        if depth > MAX_DEPTH {
            self.vim_fail(
                format!("macros stopped after playing one another {MAX_DEPTH} times"),
                cx,
            );
            return;
        }
        // One that ends in this is done, so a macro that plays itself last does not pile up.
        shared.played.pop_if(|outer| outer.done());
        shared.played.push(Played {
            keys,
            next: 0,
            times,
            repeat,
            depth,
        });
        if !playing {
            let typing = Rc::new(());
            shared.typing = Rc::downgrade(&typing);
            type_played(cx.entity().downgrade(), typing, window, cx);
        }
    }

    /// Whether the keys typed go to this view's text or the box of a search or an ex command, and
    /// so into the macro being recorded.
    pub(crate) fn vim_hears(&self, window: &Window, cx: &App) -> bool {
        let editor = gpui::Focusable::focus_handle(self.editor.read(cx), cx);
        let typed = gpui::Focusable::focus_handle(self.vim_search.read(cx), cx);
        editor.is_focused(window) || typed.is_focused(window)
    }

    /// Whether `.` is typing the last change's keys.
    fn vim_repeating(&self, cx: &App) -> bool {
        let shared = cx.global::<Shared>();
        shared.playing() && shared.played.iter().any(|played| played.repeat)
    }

    /// A command failed, for `why`: as in vim, what `@` or `.` was still to type is not typed.
    fn vim_fail(&mut self, why: impl Into<String>, cx: &mut App) {
        self.status = why.into();
        cx.global_mut::<Shared>().played.clear();
    }

    /// A command failed where vim beeps: [`CodeView::vim_fail`] with nothing said.
    fn vim_beep(&mut self, cx: &mut Context<Self>) {
        cx.global_mut::<Shared>().played.clear();
        cx.notify();
    }

    /// Leaves insert mode for one command (`ctrl-o`).
    pub fn vim_normal_once(&mut self, cx: &mut Context<Self>) {
        if !self.vim.insert {
            return;
        }
        self.vim.insert = false;
        self.vim.insert_once = Some(false);
        cx.notify();
    }

    /// After a key: returns to insert mode once the command after `ctrl-o` is done.
    pub(crate) fn vim_key_done(&mut self, cx: &mut Context<Self>) {
        match self.vim.insert_once {
            None => {}
            Some(_) if self.vim.insert => self.vim.insert_once = None,
            // The `ctrl-o` itself.
            Some(false) => self.vim.insert_once = Some(true),
            Some(true) if self.vim_idle() => {
                self.vim.insert_once = None;
                self.vim.insert = true;
                cx.notify();
            }
            Some(true) => {}
        }
    }

    /// Opens the box to type an ex command in; from a visual mode, with its lines (`'<,'>`).
    pub fn vim_ex_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vim_sync(cx);
        self.vim.count = None;
        self.vim.operator = None;
        let visual = self.vim.visual.take().is_some();
        self.vim.typing = Some(true);
        self.vim.ex = true;
        self.vim_search.update(cx, |input, cx| {
            input.set_value(if visual { "'<,'>" } else { "" }, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Runs the ex command `typed`.
    fn vim_ex(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        let ex = match vim::parse_ex(typed) {
            Ok(ex) => ex,
            Err(why) => {
                if !typed.trim().is_empty() {
                    self.vim_fail(why, cx);
                }
                cx.notify();
                return;
            }
        };
        self.vim_do(ex, window, cx);
    }

    /// Does the ex command `ex`.
    fn vim_do(&mut self, ex: vim::Ex, window: &mut Window, cx: &mut Context<Self>) {
        match ex {
            vim::Ex::Line(line, column) => {
                let text = self.editor.read(cx).text().to_string();
                let line = self.text_line(line).min(last_line(&text));
                self.vim_ex_go(&text, line, column, window, cx);
            }
            vim::Ex::GoTo(line) => {
                let text = self.editor.read(cx).text().to_string();
                match self.vim_ex_lines(&text, Some((line, line)), false, cx) {
                    Ok((line, _)) => self.vim_ex_go(&text, line, None, window, cx),
                    Err(why) => self.vim_fail(why, cx),
                }
            }
            vim::Ex::Undo { redo } => self.vim_undo(redo, window, cx),
            vim::Ex::Tab { next: true } => {
                window.dispatch_action(Box::new(crate::NextTab), cx);
            }
            vim::Ex::Tab { next: false } => {
                window.dispatch_action(Box::new(crate::PreviousTab), cx);
            }
            // The result editor applies its text, or closes unchanged.
            vim::Ex::Write { .. }
            | vim::Ex::WriteQuit { .. }
            | vim::Ex::All { write: true, .. }
                if self.scratch =>
            {
                window.dispatch_action(Box::new(crate::ApplyEdit), cx)
            }
            vim::Ex::Quit { force: false } | vim::Ex::All { force: false, .. } if self.scratch => {
                window.dispatch_action(Box::new(crate::CancelEdit), cx)
            }
            vim::Ex::Quit { force: true } | vim::Ex::All { force: true, .. } if self.scratch => {
                window.dispatch_action(Box::new(crate::DiscardEdit), cx)
            }
            vim::Ex::Write { force: false } => self.save(window, cx),
            vim::Ex::Write { force: true } => self.save_over(window, cx),
            vim::Ex::Quit { force } => self.vim_quit(force, window, cx),
            vim::Ex::WriteQuit { force } => {
                match force {
                    true => self.save_over(window, cx),
                    false => self.save(window, cx),
                }
                if self.vim_kept(cx).is_none() {
                    self.vim_quit(false, window, cx);
                }
            }
            vim::Ex::All { write, quit, force } => {
                let all = crate::AllFiles { write, quit, force };
                window.dispatch_action(Box::new(all), cx);
            }
            vim::Ex::NoHighlight => self.vim.highlight = false,
            vim::Ex::Edit { .. } | vim::Ex::Split { .. } if self.scratch => {
                self.status = "the result editor has no other files".into();
            }
            vim::Ex::Edit { path: None, force } => self.vim_reload(force, window, cx),
            vim::Ex::Edit {
                path: Some(path), ..
            } => self.vim_open(&path, None, None, window, cx),
            vim::Ex::Split {
                path: Some(path),
                down,
            } => self.vim_open(&path, None, Some(down), window, cx),
            vim::Ex::Split { path: None, down } => match down {
                true => window.dispatch_action(Box::new(crate::SplitFileDown), cx),
                false => window.dispatch_action(Box::new(crate::SplitFileRight), cx),
            },
            vim::Ex::Substitute {
                range,
                pattern,
                replacement,
                flags,
            } => self.vim_substitute(range, &pattern, &replacement, flags, window, cx),
            vim::Ex::SubstituteAgain { range, flags } => {
                self.vim_substitute_again(range, flags, window, cx)
            }
            vim::Ex::Delete { .. }
            | vim::Ex::Yank { .. }
            | vim::Ex::Shift { .. }
            | vim::Ex::Join { .. }
            | vim::Ex::Put { .. }
            | vim::Ex::Sort { .. }
            | vim::Ex::DeleteMatching { .. } => {
                if let Err(why) = self.vim_line_command(ex, window, cx) {
                    self.vim_fail(why, cx);
                }
            }
        }
        cx.notify();
    }

    /// Goes to `line` of `text`, the editor's, which is a jump: to `column`, or to the first
    /// character that is not blank.
    fn vim_ex_go(
        &mut self,
        text: &str,
        line: usize,
        column: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let column = column.unwrap_or_else(|| {
            let start = vim::line_place(text, line, 0).unwrap_or(0);
            let first = vim::apply(text, start, Motion::FirstNonBlank, None);
            text[start..first].chars().count()
        });
        let to = Location {
            path: self.location.path.clone(),
            line,
            column,
        };
        self.navigate(to, window, cx);
    }

    /// `:d`, `:y`, `:>`, `:j`, `:m`, `:t`, `:sort`, and `:g/pattern/d`, or why it cannot be done.
    fn vim_line_command(
        &mut self,
        ex: vim::Ex,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !matches!(ex, vim::Ex::Yank { .. }) && !self.vim_editable(cx) {
            return Ok(());
        }
        let text = self.editor.read(cx).text().to_string();
        if text.is_empty() {
            return Ok(());
        }
        let end = last_line(&text);
        let lines = |range, all| {
            let (first, last) = self.vim_ex_lines(&text, range, all, cx)?;
            Ok::<_, String>((first.min(end), last.min(end)))
        };
        let mut said = String::new();
        let (new, line) = match ex {
            vim::Ex::Delete { range, .. }
            | vim::Ex::Yank { range, .. }
            | vim::Ex::Shift { range, .. } => {
                let (first, last) = lines(range, false)?;
                let (operator, times) = match ex {
                    vim::Ex::Delete { register, .. } => {
                        self.vim.register = register;
                        (Operator::Delete, 1)
                    }
                    vim::Ex::Yank { register, .. } => {
                        self.vim.register = register;
                        (Operator::Yank, 1)
                    }
                    vim::Ex::Shift { left, times, .. } if left => (Operator::Outdent, times),
                    vim::Ex::Shift { times, .. } => (Operator::Indent, times),
                    _ => return Ok(()),
                };
                let start = |line| vim::line_place(&text, line, 0).unwrap_or(text.len());
                let range = vim::line_range(&text, start(first), start(last), operator);
                // Not a change for `.` to repeat.
                self.vim.recording.clear();
                let at = self.vim_at(cx).1;
                self.vim_operate_times((operator, times), &text, range, true, window, cx);
                match operator {
                    Operator::Yank => self.vim_go(&text, at, window, cx),
                    Operator::Indent | Operator::Outdent => {
                        let text = self.editor.read(cx).text().to_string();
                        let start = vim::line_place(&text, last, 0).unwrap_or(0);
                        let to = vim::apply(&text, start, Motion::FirstNonBlank, None);
                        self.vim_go(&text, to, window, cx);
                    }
                    _ => {}
                }
                return Ok(());
            }
            vim::Ex::Join { range, spaces } => {
                let (first, last) = lines(range, false)?;
                let start = vim::line_place(&text, first, 0).unwrap_or(0);
                self.vim.recording.clear();
                match vim::join_as(&text, start, Some(last - first + 1), spaces) {
                    Some(edit) => self.vim_edit(edit, false, window, cx),
                    None => self.vim_beep(cx),
                }
                return Ok(());
            }
            vim::Ex::Put { range, to, copy } => {
                let above = match to.address {
                    Some(address) => lines(Some((address.into(), address.into())), false)?.0 + 1,
                    None => 0,
                };
                let above = above.checked_add_signed(to.by).filter(|n| *n <= end + 1);
                let above = above.ok_or("no such line")?;
                vim::put_lines(&text, lines(range, false)?, above, copy)?
            }
            vim::Ex::Sort { range, by } => {
                let (first, last) = lines(range, true)?;
                (vim::sort_lines(&text, (first, last), by), first)
            }
            vim::Ex::DeleteMatching {
                range,
                pattern,
                others,
            } => {
                let lines = lines(range, true)?;
                let typed = self
                    .vim_ex_pattern(&pattern, cx)
                    .ok_or("no pattern: g/pattern/d")?;
                let pattern = vim::search_pattern(&typed, false)
                    .map_err(|why| format!("bad pattern {typed}: {why}"))?
                    .ok_or("no pattern: g/pattern/d")?;
                let (new, line, count) = vim::delete_matching(&text, lines, &pattern, others)
                    .ok_or_else(|| format!("not found: {typed}"))?;
                said = format!("{} deleted", crate::activity::counted(count, "line"));
                (new, line)
            }
            _ => return Ok(()),
        };
        // Not a change for `.` to repeat.
        self.vim.recording.clear();
        let start = vim::line_place(&new, line.min(last_line(&new)), 0).unwrap_or(0);
        let cursor = vim::apply(&new, start, Motion::FirstNonBlank, None);
        match vim::change(&text, &new) {
            Some(change) => {
                let edit = vim::Edit {
                    range: change.at..change.at + change.old.len(),
                    cursor,
                    text: change.new,
                };
                self.vim_edit(edit, false, window, cx);
            }
            None => self.vim_go(&new, cursor, window, cx),
        }
        self.status = said;
        Ok(())
    }

    /// The pattern of an ex command, `typed`, or the last search's when that is empty. As in vim it
    /// is the last search then, for `n`, in the direction that went.
    fn vim_ex_pattern(&mut self, typed: &str, cx: &mut App) -> Option<String> {
        let last = cx.global::<Shared>().search.as_ref();
        if typed.is_empty() {
            let last = last?;
            return Some(match last.word {
                true => vim::whole_word(&last.pattern),
                false => last.pattern.clone(),
            });
        }
        let search = Search {
            pattern: typed.to_owned(),
            forward: last.is_none_or(|last| last.forward),
            word: false,
        };
        self.vim_searched(search, cx);
        self.vim.highlight = true;
        Some(typed.to_owned())
    }

    /// The first and last lines of `text`, the editor's, that `range` names (from 0): the cursor's
    /// when it is `None`, or every line's when `all`. Or why it names none.
    fn vim_ex_lines(
        &self,
        text: &str,
        range: Option<vim::LineRange>,
        all: bool,
        cx: &App,
    ) -> Result<(usize, usize), String> {
        let cursor = vim::line_column(text, self.editor.read(cx).cursor()).0;
        let last = last_line(text);
        let Some((a, b)) = range else {
            return Ok(match all {
                true => (0, last),
                false => (cursor, cursor),
            });
        };
        let visual = self.vim.history.last_visual;
        let first_line = self.first_line;
        // A conflict's result editor has only its own lines of the file.
        let outside = |line: vim::Line| match line.address {
            vim::Address::Line(line) if line < first_line || line > first_line + last => Some(line),
            _ => None,
        };
        if let Some(line) = outside(a).or(outside(b)).filter(|_| self.scratch) {
            return Err(format!(
                "line {} is not in the result being edited",
                line + 1
            ));
        }
        let resolve = |line: vim::Line| -> Result<usize, String> {
            let at = match line.address {
                vim::Address::Line(line) => line.saturating_sub(first_line),
                vim::Address::Current => cursor.min(last),
                vim::Address::Last => last,
                vim::Address::VisualStart | vim::Address::VisualEnd => {
                    let selected = visual.ok_or("no visual selection")?;
                    match line.address {
                        vim::Address::VisualStart => selected.anchor.min(selected.head).0,
                        _ => selected.anchor.max(selected.head).0,
                    }
                }
                vim::Address::Mark(mark) => {
                    let set = self.marked(mark, cx);
                    let set = set.filter(|at| at.path == self.location.path);
                    set.ok_or_else(|| format!("mark {mark} is not set in this file"))?
                        .line
                }
            };
            match line.by {
                0 => Ok(at.min(last)),
                by => (at.checked_add_signed(by).filter(|at| *at <= last))
                    .ok_or_else(|| "no such line".to_owned()),
            }
        };
        let (a, b) = (resolve(a)?, resolve(b)?);
        Ok((a.min(b), a.max(b)))
    }

    /// `:e` with no file: reads the shown one from disk again, `:e!` dropping unsaved edits.
    fn vim_reload(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.modified(cx) {
            if !force {
                self.vim_fail("unsaved edits; :e! drops them", cx);
                return;
            }
            self.reload_text(self.saved.clone(), window, cx);
        }
        // Read even with the size and time it last had.
        self.disk_stamp = None;
        self.check_disk(window, cx);
    }

    /// Opens the file named at the cursor, or by the text selected, at the line written after it.
    fn vim_go_to_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vim_sync(cx);
        (self.vim.count, self.vim.operator) = (None, None);
        let (text, at) = self.vim_at(cx);
        let named = match self.vim.visual.take() {
            Some(visual) => {
                let range = vim::visual_range(&text, visual.anchor, visual.head, false);
                Some((text[range].trim().to_owned(), None)).filter(|(name, _)| !name.is_empty())
            }
            None => vim::file_at(&text, at),
        };
        match named {
            _ if self.scratch => self.status = "the result editor has no other files".into(),
            Some((name, line)) => self.vim_open(&name, line, None, window, cx),
            None => self.vim_fail("no file named at the cursor", cx),
        }
        cx.notify();
    }

    /// Opens the file `typed` names, from the repository's root, else from the shown file's
    /// directory, at `line` (from 0) when one is given: in this pane, or in a new one below
    /// (`split` is `Some(true)`) or to the right.
    fn vim_open(
        &mut self,
        typed: &str,
        line: Option<usize>,
        split: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.repo().root().to_path_buf();
        let shown = self.location.path.clone();
        let beside = shown.parent().unwrap_or(Path::new(""));
        let named: Vec<PathBuf> = [Path::new(""), beside]
            .into_iter()
            .filter_map(|dir| from_root(&root, dir, typed))
            .collect();
        let missing = format!("no file {typed}");
        let of = Some((root.clone(), self.rev.clone()));
        let open = move |path| crate::OpenFromTree {
            path,
            of,
            beside: split.is_some(),
            down: split == Some(true),
            at: line.map(|line| (line, 0)),
        };
        let Some(rev) = self.rev.clone() else {
            match named.into_iter().find(|path| root.join(path).is_file()) {
                Some(path) => window.dispatch_action(Box::new(open(path)), cx),
                None => self.vim_fail(missing, cx),
            }
            return;
        };
        let listing = cx.background_spawn(async move {
            let repo = Repo::discover(&root).map_err(|e| e.to_string())?;
            repo.files(Some(&rev)).map_err(|e| e.to_string())
        });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let found = listed.map(|files| named.into_iter().find(|p| files.contains(p)));
                match found {
                    Ok(Some(path)) => window.dispatch_action(Box::new(open(path)), cx),
                    Ok(None) => this.status = missing,
                    Err(error) => this.status = error,
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Why `:q` does not close the tab: what the shown file would lose.
    fn vim_kept(&self, cx: &App) -> Option<String> {
        let path = self.location.path.display();
        match (self.modified(cx), self.gone()) {
            (true, _) => Some(format!(
                "{path} has unsaved edits: :w saves them, :q! drops them"
            )),
            (false, true) => Some(format!(
                "{path} was deleted on disk: :w writes it again, :q! drops it"
            )),
            (false, false) => None,
        }
    }

    /// Closes the tab (`:q`), with unsaved edits to the shown file, or its text once it was deleted
    /// on disk, only when `force` (`:q!`), dropping them. With such a file navigated away from,
    /// shows that one instead, as vim does before its last window closes.
    fn vim_quit(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(why) = self.vim_kept(cx) {
            if !force {
                self.vim_fail(why, cx);
                return;
            }
            self.drop_shown(window, cx);
        }
        let Some(path) = self.left_unsaved().into_iter().next() else {
            window.dispatch_action(Box::new(crate::CloseTab), cx);
            return;
        };
        self.open_file(&path, window, cx);
        if let Some(why) = self.vim_kept(cx) {
            self.vim_fail(why, cx);
        }
    }

    /// `:s`: replaces `pattern` (the last search's when empty) with `replacement` in the lines
    /// `range` names.
    fn vim_substitute(
        &mut self,
        range: Option<vim::LineRange>,
        pattern: &str,
        replacement: &str,
        flags: vim::SubstituteFlags,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pattern) = self.vim_ex_pattern(pattern, cx) else {
            self.vim_fail("no pattern: s/pattern/replacement/", cx);
            return;
        };
        let last = (pattern.clone(), replacement.to_owned(), flags);
        cx.global_mut::<Shared>().last_substitute = Some(last);
        let text = self.editor.read(cx).text().to_string();
        let lines = match self.vim_ex_lines(&text, range, false, cx) {
            Ok(lines) => lines,
            Err(why) => return self.vim_fail(why, cx),
        };
        let matches = match vim::substitutions(&text, lines, &pattern, replacement, flags) {
            Ok(matches) => matches,
            Err(why) => return self.vim_fail(format!("bad pattern {pattern}: {why}"), cx),
        };
        if matches.is_empty() {
            return self.vim_fail(format!("not found: {pattern}"), cx);
        }
        if !self.vim_editable(cx) {
            return;
        }
        // Not a change for `.` to repeat.
        self.vim.recording.clear();
        if flags.confirm {
            let asking = Asking {
                total: matches.len(),
                left: matches.into(),
                with: replacement.to_owned(),
                lines: Default::default(),
                text: self.editor.read(cx).text().clone(),
            };
            return self.vim_ask(asking, window, cx);
        }
        let new = vim::replace_matches(&text, &matches);
        if let Some(change) = vim::change(&text, &new) {
            // The last line changed, as vim leaves it.
            let after = matches.last().map_or(0, |last| text.len() - last.range.end);
            let cursor = vim::apply(&new, new.len() - after, Motion::FirstNonBlank, None);
            self.vim_change(change, cursor, window, cx);
        }
        self.vim_say_changed(matches.iter().map(|m| m.line).collect());
    }

    /// Makes `change` to the text, then puts the cursor at byte `cursor`.
    fn vim_change(
        &mut self,
        change: vim::Change,
        cursor: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edit = vim::Edit {
            range: change.at..change.at + change.old.len(),
            cursor,
            text: change.new,
        };
        self.vim_edit(edit, false, window, cx);
    }

    /// Says how many lines `:s` changed, once it is done.
    fn vim_say_changed(&mut self, lines: std::collections::BTreeSet<usize>) {
        self.status = match lines.len() {
            0 => String::new(),
            n => format!("{} changed", crate::activity::counted(n, "line")),
        };
    }

    /// Asks about the first of the matches left, with that selected and in view.
    fn vim_ask(&mut self, asking: Asking, window: &mut Window, cx: &mut Context<Self>) {
        let Some(range) = asking.left.front().map(|next| next.range.clone()) else {
            return;
        };
        self.vim_go(&asking.text.to_string(), range.start, window, cx);
        self.editor.update(cx, |state, cx| {
            state.set_selected_range_with_direction(range, true, cx);
        });
        self.vim.pending = Some(Pending::Substitute(Box::new(asking)));
    }

    /// Takes `key` as the answer for the match asked about: `y` replaces it, `n` does not, `a`
    /// replaces it and all the rest, `l` it alone, and `q` none more. After another key it asks
    /// again.
    fn vim_answer(
        &mut self,
        mut asking: Asking,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Not keys for `.` to type.
        self.vim.recording.clear();
        if *self.editor.read(cx).text() != asking.text {
            return self.vim_fail("the text changed; no more is replaced", cx);
        }
        let replaced = match key {
            "y" | "l" => 1,
            "a" => asking.left.len(),
            "n" | "q" => 0,
            _ => return self.vim_ask(asking, window, cx),
        };
        let mut cursor = asking.left.front().map_or(0, |asked| asked.range.start);
        let replaced: Vec<_> = asking.left.drain(..replaced).collect();
        match key {
            "n" => drop(asking.left.pop_front()),
            "l" | "q" => asking.left.clear(),
            _ => {}
        }
        if let Some(last) = replaced.last() {
            let text = asking.text.to_string();
            let new = vim::replace_matches(&text, &replaced);
            let after = |at: usize| new.len() - (text.len() - at);
            for next in &mut asking.left {
                next.range = after(next.range.start)..after(next.range.end);
            }
            // As vim leaves it.
            let motion = match key {
                "a" => Motion::FirstNonBlank,
                _ => Motion::LineStart,
            };
            cursor = vim::apply(&new, after(last.range.end), motion, None);
            if let Some(change) = vim::change(&text, &new) {
                self.vim_change(change, cursor, window, cx);
            }
            asking.lines.extend(replaced.iter().map(|m| m.line));
            asking.text = self.editor.read(cx).text().clone();
        }
        if !asking.left.is_empty() {
            return self.vim_ask(asking, window, cx);
        }
        self.vim_go(&asking.text.to_string(), cursor, window, cx);
        self.vim_say_changed(asking.lines);
    }

    /// Whether the view is in plain normal mode, waiting for a command: where a change's keys
    /// start.
    fn vim_idle(&self) -> bool {
        let vim = &self.vim;
        !vim.insert
            && vim.count.is_none()
            && vim.operator.is_none()
            && vim.pending.is_none()
            && vim.register.is_none()
            && vim.visual.is_none()
            && vim.typing.is_none()
            && !self.going_to_line
            && !self.renaming
    }

    /// Records `keystroke` for `.`: in plain normal mode the keys before it, if they changed
    /// the text, become the last change, and a new recording starts. One after the first key of a
    /// sequence (`g u w`) goes on with it.
    pub(crate) fn vim_record(
        &mut self,
        keystroke: &gpui::Keystroke,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.follow_lines(cx);
        if !is_escape(keystroke) {
            self.vim.indented = match keystroke.key.as_str() {
                // The name of a register, say.
                _ if self.vim.pending.is_some() => false,
                "o" | "c" | "enter" => true,
                key => key == "s" && keystroke.modifiers.shift,
            };
        }
        if self.vim_repeating(cx) {
            return;
        }
        if self.vim_idle() && !window.has_pending_keystrokes() {
            self.vim_commit(cx);
            if self.vim.edited && !self.vim.recording.is_empty() {
                cx.global_mut::<Shared>().last_change = std::mem::take(&mut self.vim.recording);
            }
            self.vim.recording.clear();
            self.vim.edited = false;
        }
        self.vim.recording.push(keystroke.clone());
    }

    /// Notes that the text changed, for [`CodeView::vim_record`]: only while keys are recorded,
    /// so a change from outside (a reload) or from `u` and `.` is not a change to repeat.
    pub(crate) fn vim_text_changed(&mut self, cx: &App) {
        self.vim.history.changed = true;
        self.vim.matches_stale = true;
        if !self.vim_repeating(cx) && !self.vim.recording.is_empty() {
            self.vim.edited = true;
        }
    }

    /// Adds what was typed up to now to the history, before another text takes the shown one's
    /// place.
    pub(crate) fn vim_settle(&mut self, cx: &mut Context<Self>) {
        if self.vim_on(cx) {
            self.vim_commit(cx);
        }
    }

    /// Keeps the history of `was`, navigated away from, and takes back that of `to`, shown now.
    pub(crate) fn vim_shown(&mut self, was: PathBuf, to: &Path, cx: &mut Context<Self>) {
        let next = self.vim.left.remove(to).unwrap_or_default();
        let history = std::mem::replace(&mut self.vim.history, next);
        if !history.undo.is_empty() || !history.redo.is_empty() {
            self.vim.left.insert(was, history);
        }
        // Its text may be another than when it was left: a change of its own.
        self.vim.history.changed = true;
        self.follow_lines(cx);
        self.vim_text_replaced();
    }

    /// Has the marks of the files at or in `from`, moved to `to`, and the changes `u` and `ctrl-r`
    /// know of, go with them.
    pub(crate) fn vim_moved(&mut self, from: &Path, to: &Path) {
        let moved = |path: &mut PathBuf| {
            if let Some(there) = files::moved(path, from, to) {
                *path = there;
            }
        };
        let follow = |marks: &mut Marks| {
            let kept = std::mem::take(marks).into_iter();
            marks.extend(kept.map(|((mut path, letter), mut mark)| {
                moved(&mut path);
                moved(&mut mark.path);
                ((path, letter), mark)
            }));
        };
        let vim = &mut self.vim;
        follow(&mut vim.marks);
        for history in vim.left.values_mut().chain([&mut vim.history]) {
            history.marks_before.iter_mut().for_each(follow);
            for (before, after) in history.undo_marks.iter_mut().chain(&mut history.redo_marks) {
                follow(before);
                follow(after);
            }
        }
        let left = std::mem::take(&mut vim.left).into_iter();
        vim.left = left
            .map(|(mut path, history)| {
                moved(&mut path);
                (path, history)
            })
            .collect();
        // The file shown was left at its old path to be shown at the new one.
        if let Some(history) = vim.left.remove(&self.location.path) {
            vim.history = history;
            vim.history.changed = true;
        }
    }

    /// Adds the shown file's reload to its history.
    pub(crate) fn vim_reloaded(&mut self, cx: &mut Context<Self>) {
        self.vim.history.changed = true;
        self.vim_settle(cx);
        self.vim_text_replaced();
    }

    /// Ends what was begun in the text before it was replaced (another file shown, a reload
    /// from disk): its places are of the old text.
    fn vim_text_replaced(&mut self) {
        self.occurrences_edited();
        self.in_file.text_changed();
        let vim = &mut self.vim;
        vim.matches_stale = true;
        vim.block_insert = None;
        vim.insert_times = None;
        vim.visual = None;
        vim.operator = None;
        vim.replacing = None;
        vim.replace_times = None;
        (vim.pending).take_if(|pending| matches!(pending, Pending::Substitute(_)));
    }

    /// Where mark `mark` is. An uppercase one is where it was set last in any view of the
    /// repository.
    fn marked<'a>(&'a self, mark: char, cx: &'a App) -> Option<&'a Location> {
        let key = self.mark_key(mark);
        let own = self.vim.marks.get(&key);
        let set = (cx
            .try_global::<Shared>()
            .filter(|_| mark.is_ascii_uppercase()))
        .and_then(|shared| shared.marks.get(&(self.repo().root().to_path_buf(), mark)));
        let Some(set) = set else {
            return own;
        };
        if set.editor == self.editor.entity_id() {
            return own;
        }
        match set.by.upgrade() {
            // It followed the edits made there.
            Some(by) => by.read(cx).vim.marks.get(&key),
            None => Some(&set.at),
        }
    }

    /// Where mark `mark` is kept: a lowercase letter's in the shown file, as in vim, another's
    /// in every file.
    pub fn mark_key(&self, mark: char) -> (PathBuf, char) {
        match mark.is_ascii_lowercase() {
            true => (self.location.path.clone(), mark),
            false => (PathBuf::new(), mark),
        }
    }

    /// Has the marks in the shown file, at `path`, and the places its history keeps follow the
    /// lines as `shift` says. As in vim, a mark goes with its line when that is deleted, and
    /// the place to insert again at too; the others stay, on the line in its place.
    pub(crate) fn vim_shift(&mut self, path: &Path, shift: &LineShift) {
        let vim = &mut self.vim;
        let history = &mut vim.history;
        if history.marks_before.is_none() {
            history.marks_before = Some(vim.marks.clone());
        }
        vim.marks.retain(|_, mark| {
            if mark.path != path {
                return true;
            }
            let line = shift.line(mark.line);
            mark.line = line.unwrap_or(mark.line);
            line.is_ok()
        });
        history.last_insert =
            (history.last_insert).and_then(|(line, column)| Some((shift.line(line).ok()?, column)));
        let selected = history.last_visual.iter_mut();
        let ends = selected.flat_map(|last| [&mut last.anchor, &mut last.head]);
        for (line, _) in ends.chain(&mut history.undo_at) {
            *line = shift.nearest(*line);
        }
    }

    /// Puts the marks as they were on one side of a change just undone or redone: of the marks
    /// `were` before that, the ones as they are `from` on the other side go back to their places
    /// `to`, those gone with the change come back, and those set or moved since stay.
    fn vim_restore_marks(&mut self, from: &Marks, to: &Marks, were: &Marks) {
        for (key, mark) in to {
            if from.get(key) == were.get(key) {
                self.vim.marks.insert(key.clone(), mark.clone());
            }
        }
    }

    /// Adds what changed in the text since the last change `u` knows of to its history. The
    /// editor's own history is not used: it replays only while the editor is editable, which
    /// it is not in normal mode, and vim undoes a whole change, not each edit in it.
    fn vim_commit(&mut self, cx: &mut Context<Self>) {
        if self.vim.history.shadow.is_some() && !std::mem::take(&mut self.vim.history.changed) {
            return;
        }
        self.follow_lines(cx);
        let text = self.editor.read(cx).text().to_string();
        let history = &mut self.vim.history;
        let marks_before = history.marks_before.take();
        let Some(shadow) = history.shadow.replace(text) else {
            return;
        };
        let text = history.shadow.as_deref().unwrap_or_default();
        if let Some(change) = vim::change(&shadow, text) {
            let marks = self.vim.marks.clone();
            let before = marks_before.unwrap_or_else(|| marks.clone());
            history.undo_marks.push((before, marks));
            history.undo_at.push(vim::line_column(text, change.at));
            history.undo.push(change);
            history.redo.clear();
            history.redo_marks.clear();
            history.change_index = None;
        }
    }

    /// Goes to the place of an older change (`g;`), or a newer one after it (`g,`), by the
    /// count.
    pub fn vim_change_list(&mut self, older: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.vim_sync(cx);
        let count = self.vim.count.take().unwrap_or(1).max(1);
        let changes = self.vim.history.undo.len();
        if changes == 0 {
            self.vim_fail("no changes", cx);
            cx.notify();
            return;
        }
        let to = match (self.vim.history.change_index, older) {
            (None, true) => changes.checked_sub(count),
            (None, false) => None,
            (Some(i), true) => i.checked_sub(count),
            (Some(i), false) => i.checked_add(count).filter(|j| *j < changes),
        };
        let Some(to) = to else {
            self.vim_fail(
                match older {
                    true => "at the oldest change",
                    false => "at the newest change",
                },
                cx,
            );
            cx.notify();
            return;
        };
        self.vim.history.change_index = Some(to);
        let text = self.editor.read(cx).text().to_string();
        let (line, column) = self.vim.history.undo_at[to];
        let at = vim::line_place(&text, line, column).unwrap_or(text.len());
        self.vim_go(&text, at, window, cx);
    }

    /// Enters insert mode where it was last left (`gi`), or at the cursor.
    pub fn vim_insert_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vim_sync(cx);
        if let Some(at) = self.vim.history.last_insert {
            let text = self.editor.read(cx).text().to_string();
            self.vim_go(&text, spot_byte(&text, at), window, cx);
        }
        self.vim_insert(false, window, cx);
    }

    /// Repeats the last `:s` on the cursor's line without its flags (`&`), or on every line
    /// with them when `everywhere` (`g&`).
    pub fn vim_repeat_substitute(
        &mut self,
        everywhere: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.vim.count = None;
        let all = (vim::Address::Line(0).into(), vim::Address::Last.into());
        self.vim_substitute_again(everywhere.then_some(all), everywhere, window, cx);
    }

    /// Repeats the last `:s` in the lines `range` names, with its flags when `flags` (`:s`, `:&&`).
    fn vim_substitute_again(
        &mut self,
        range: Option<vim::LineRange>,
        flags: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let last = cx.global::<Shared>().last_substitute.clone();
        let Some((pattern, replacement, last)) = last else {
            self.vim_fail("no substitute to repeat", cx);
            cx.notify();
            return;
        };
        let flags = if flags { last } else { Default::default() };
        self.vim_substitute(range, &pattern, &replacement, flags, window, cx);
        // `&` keeps the flags of the `:s` it repeats for the next `g&`.
        cx.global_mut::<Shared>().last_substitute = Some((pattern, replacement, last));
        cx.notify();
    }

    /// Undoes (or with `redo`, redoes) the last change, the count's times, with the cursor
    /// where it was made.
    pub fn vim_undo(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.vim.operator = None;
        self.vim.visual = None;
        let count = self.vim.count.take().unwrap_or(1).max(1);
        // Not a change for `.` to repeat.
        self.vim.recording.clear();
        if !self.vim_editable(cx) {
            return;
        }
        let mut at = None;
        for _ in 0..count {
            let change = match redo {
                true => self.vim.history.redo.pop(),
                false => self.vim.history.undo.pop(),
            };
            let Some(change) = change else {
                break;
            };
            let (now, was) = match redo {
                true => (&change.old, &change.new),
                false => (&change.new, &change.old),
            };
            let range = change.at..change.at + now.len();
            let marks_were = self.vim.marks.clone();
            self.editor.update(cx, |state, cx| {
                state.set_selected_range_with_direction(range, false, cx);
                state.replace(was.as_str(), window, cx);
            });
            at = Some(change.at);
            if !redo {
                self.vim.history.undo_at.pop();
            }
            self.follow_lines(cx);
            self.vim.history.marks_before = None;
            // The marks as they were on that side of the change.
            let marks = match redo {
                true => self.vim.history.redo_marks.pop(),
                false => self.vim.history.undo_marks.pop(),
            };
            if let Some((before, after)) = &marks {
                match redo {
                    true => self.vim_restore_marks(before, after, &marks_were),
                    false => self.vim_restore_marks(after, before, &marks_were),
                }
            }
            let marks = marks.unwrap_or_default();
            match redo {
                true => {
                    let text = self.editor.read(cx).text().to_string();
                    let made = vim::line_column(&text, change.at);
                    self.vim.history.undo_at.push(made);
                    self.vim.history.undo.push(change);
                    self.vim.history.undo_marks.push(marks);
                }
                false => {
                    self.vim.history.redo.push(change);
                    self.vim.history.redo_marks.push(marks);
                }
            }
        }
        let text = self.editor.read(cx).text().to_string();
        let Some(at) = at else {
            self.status = match redo {
                true => "already at the newest change".into(),
                false => "already at the oldest change".into(),
            };
            cx.notify();
            return;
        };
        let at = vim::after_delete(&text, at.min(text.len()), false);
        self.vim.history.shadow = Some(text.clone());
        self.vim.history.changed = false;
        self.vim_go(&text, at, window, cx);
    }

    /// Types the last change's keys again after this key is done; a count takes the place of
    /// the change's own, as in vim (`3dw` then `2.` deletes two words).
    pub fn vim_repeat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.vim.count.take();
        self.vim.recording.clear();
        let last = &mut cx.global_mut::<Shared>().last_change;
        if last.is_empty() {
            return self.vim_beep(cx);
        }
        if let Some(count) = count {
            *last = with_count(last, count);
        }
        let keys = last.clone();
        self.vim_type(keys, 1, true, window, cx);
    }

    /// Whether the view's file can be edited; else says it is read-only, in normal mode.
    fn vim_editable(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(why) = self.read_only() {
            self.vim.count = None;
            self.vim.visual = None;
            self.vim_fail(why, cx);
            cx.notify();
            return false;
        }
        true
    }

    /// Makes `edit` to the text, then puts the cursor where it says; in insert mode when
    /// `insert`.
    fn vim_edit(
        &mut self,
        edit: vim::Edit,
        insert: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = edit.range.clone();
        self.editor.update(cx, |state, cx| {
            state.set_selected_range_with_direction(range, false, cx);
            state.replace(&edit.text, window, cx);
        });
        self.vim.insert = insert;
        let text = self.editor.read(cx).text().to_string();
        self.vim_go(&text, edit.cursor.min(text.len()), window, cx);
    }

    /// `x` and `X` (`before`): deletes the count's characters at or before the cursor, as
    /// `dl` and `dh`; `s` (`change`) changes them, as `cl`.
    pub fn vim_delete_char(
        &mut self,
        before: bool,
        change: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let operator = match change {
            true => Operator::Change,
            false => Operator::Delete,
        };
        self.vim_operator(operator, window, cx);
        if self.vim.operator.is_some() {
            let motion = match before {
                true => Motion::Left,
                false => Motion::Right,
            };
            self.vim_move(motion, window, cx);
        }
    }

    /// `S`: changes the count's lines, as `cc`.
    pub fn vim_change_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vim_operator(Operator::Change, window, cx);
        if self.vim.operator.is_some() {
            self.vim_operator(Operator::Change, window, cx);
        }
    }

    /// Replaces the character at the cursor, and the count's after it, or in a visual mode those
    /// selected, with `with` (`r`).
    fn vim_replace(
        &mut self,
        with: char,
        count: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.vim_editable(cx) {
            return;
        }
        self.vim_sync(cx);
        if let Some(visual) = self.vim.visual.take() {
            return self.vim_replace_selected(visual, with, window, cx);
        }
        let (text, at) = self.vim_at(cx);
        match vim::replace_chars(&text, at, with, count) {
            Some(edit) => self.vim_edit(edit, false, window, cx),
            None => self.vim_beep(cx),
        }
    }

    /// Replaces each character of `visual`, a visual mode's selection, but its line breaks with
    /// `with`.
    fn vim_replace_selected(
        &mut self,
        visual: Selecting,
        with: char,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.editor.read(cx).text().to_string();
        let (anchor, head) = (visual.anchor, visual.head);
        let ranges = match visual.block {
            true => vim::block_ranges(&text, anchor, head, visual.to_end),
            false => vec![vim::visual_range(&text, anchor, head, visual.line)],
        };
        self.editor.update(cx, |state, cx| {
            for range in ranges.iter().rev() {
                let new = vim::fill(&text[range.clone()], with);
                state.set_selected_range_with_direction(range.clone(), false, cx);
                state.replace(&new, window, cx);
            }
        });
        let text = self.editor.read(cx).text().to_string();
        let start = ranges.first().map_or(0, |range| range.start);
        self.vim_go(&text, start, window, cx);
    }

    /// Opens a line below the cursor's, or above when `above`, in insert mode (`o`, `O`).
    pub fn vim_open_line(&mut self, above: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.vim.count.take();
        if !self.vim_editable(cx) {
            return;
        }
        let (text, at) = self.vim_at(cx);
        let edit = vim::open_line(&text, at, above);
        let line = match above {
            true => {
                let (indent, newline) = edit.text.split_at(edit.cursor - edit.range.start);
                format!("{newline}{indent}")
            }
            false => edit.text.clone(),
        };
        self.vim_edit(edit, true, window, cx);
        self.vim_insert_times(count, line, cx);
    }

    /// `A` and `I` (`start`): insert mode at the line's end, or before its first character
    /// that is not blank.
    pub fn vim_insert_at(&mut self, start: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.vim.count.take();
        if !self.vim_editable(cx) {
            return;
        }
        let motion = match start {
            true => Motion::FirstNonBlank,
            false => Motion::LineEnd,
        };
        self.vim_move(motion, window, cx);
        self.vim.count = count;
        self.vim_insert(!start, window, cx);
    }

    /// Joins the cursor's line with the next, or the count's lines, or in a visual mode those
    /// selected (`J`, or `gJ` without `spaces`).
    pub fn vim_join(&mut self, spaces: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.vim_sync(cx);
        let mut count = self.vim.count.take();
        if !self.vim_editable(cx) {
            return;
        }
        let (text, mut at) = self.vim_at(cx);
        if let Some(Selecting { anchor, head, .. }) = self.vim.visual.take() {
            at = anchor.min(head);
            count = Some(text[at..anchor.max(head)].matches('\n').count() + 1);
            self.vim_go(&text, at, window, cx);
        }
        match vim::join_as(&text, at, count, spaces) {
            Some(edit) => self.vim_edit(edit, false, window, cx),
            None => self.vim_beep(cx),
        }
    }

    /// Adds `sign` times the count to the number at or after the cursor (`ctrl-a`, `ctrl-x`),
    /// or to the first number of each selected line in a visual mode.
    pub fn vim_increment(&mut self, sign: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.vim_sync(cx);
        let count = self.vim.count.take().unwrap_or(1).max(1);
        if !self.vim_editable(cx) {
            return;
        }
        let delta = sign.saturating_mul(i64::try_from(count).unwrap_or(i64::MAX));
        let (text, at) = self.vim_at(cx);
        let edit = match self.vim.visual.take() {
            Some(visual) if visual.block => {
                let ranges = vim::block_ranges(&text, visual.anchor, visual.head, visual.to_end);
                vim::increment_ranges(&text, &ranges, delta)
            }
            Some(visual) => {
                let range = match visual.line {
                    true => vim::line_range(&text, visual.anchor, visual.head, Operator::Delete),
                    false => vim::visual_range(&text, visual.anchor, visual.head, false),
                };
                vim::increment_lines(&text, range, delta)
            }
            None => vim::increment(&text, at, delta),
        };
        match edit {
            Some(edit) => self.vim_edit(edit, false, window, cx),
            None => {
                self.vim_fail("no number", cx);
                cx.notify();
            }
        }
    }

    /// Closes what escape closes before it is vim's: the box for a line or a new name, or a search
    /// that runs. Whether there was one.
    fn escape_closes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.go_to_line_close(window, cx)
            || self.rename_close(window, cx)
            || self.cancel_search(cx)
            || (!self.vim_on(cx) && self.close_find_bar(window, cx))
    }

    /// Returns to normal mode, with the cursor on the character before it as vim leaves it.
    pub fn vim_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vim.register = None;
        self.vim.count = None;
        self.vim.operator = None;
        match self.vim.pending.take() {
            None => {}
            Some(Pending::Substitute(asking)) => {
                cx.notify();
                return self.vim_answer(*asking, "q", window, cx);
            }
            Some(_) => return cx.notify(),
        }
        if self.vim_search_close(window, cx).is_some() {
            return;
        }
        self.vim_sync(cx);
        if let Some(visual) = self.vim.visual.take() {
            let text = self.editor.read(cx).text().to_string();
            self.vim_go(&text, visual.head, window, cx);
            return;
        }
        if !self.vim.insert {
            if !self.close_find_bar(window, cx) {
                window.dispatch_action(Box::new(crate::DismissNotice), cx);
            }
            return;
        }
        self.vim_drop_indent(window, cx);
        self.vim_insert_times_done(window, cx);
        self.vim_replace_times_done(window, cx);
        self.vim.insert = false;
        self.follow_lines(cx);
        let (text, at) = self.vim_at(cx);
        self.vim.history.last_insert = Some(vim::line_column(&text, at));
        self.vim.replacing = None;
        if self.vim.block_insert.is_some() {
            self.vim_block_insert_done(window, cx);
        }
        // Not the motion, which fails at the line's start.
        let (text, at) = self.vim_at(cx);
        let to = vim::apply(&text, at, Motion::Left, None);
        self.vim.column = None;
        self.vim_go(&text, to, window, cx);
    }
}

/// Adds the vim actions' handlers to a code view's element.
pub(crate) fn handlers(element: gpui::Div, cx: &mut Context<CodeView>) -> gpui::Div {
    macro_rules! motions {
        ($element:expr, $($action:ident => $motion:expr),* $(,)?) => {
            $element$(.on_action(cx.listener(|this, _: &$action, window, cx| {
                this.vim_move($motion, window, cx);
            })))*
        };
    }
    macro_rules! counts {
        ($element:expr, $($action:ident => $digit:expr),* $(,)?) => {
            $element$(.on_action(cx.listener(|this, _: &$action, _, cx| {
                this.vim_count($digit, cx);
            })))*
        };
    }
    let element = motions!(
        element,
        Left => Motion::Left,
        Down => Motion::Down,
        Up => Motion::Up,
        Right => Motion::Right,
        NextWord => Motion::NextWord,
        PreviousWord => Motion::PreviousWord,
        WordEnd => Motion::WordEnd,
        FirstNonBlank => Motion::FirstNonBlank,
        LineEnd => Motion::LineEnd,
        FileStart => Motion::FileStart,
        FileEnd => Motion::FileEnd,
        ParagraphForward => Motion::ParagraphForward,
        ParagraphBack => Motion::ParagraphBack,
        MatchingBracket => Motion::MatchingBracket,
        SentenceForward => Motion::SentenceForward,
        SentenceBack => Motion::SentenceBack,
        LineBelow => Motion::LineBelow,
        LineAbove => Motion::LineAbove,
        LineOn => Motion::LineOn,
        Column => Motion::Column,
        NextBigWord => Motion::NextBigWord,
        PreviousBigWord => Motion::PreviousBigWord,
        BigWordEnd => Motion::BigWordEnd,
        WordEndBack => Motion::WordEndBack,
        BigWordEndBack => Motion::BigWordEndBack,
    );
    let element = counts!(
        element,
        Count1 => 1, Count2 => 2, Count3 => 3, Count4 => 4, Count5 => 5,
        Count6 => 6, Count7 => 7, Count8 => 8, Count9 => 9,
    );
    macro_rules! objects {
        ($element:expr, $($action:ident => $object:expr, $around:expr);* $(;)?) => {
            $element$(.on_action(cx.listener(|this, _: &$action, window, cx| {
                this.vim_object($object, $around, window, cx);
            })))*
        };
    }
    use vim::Object::{BigWord, Pair, Paragraph, Quote, Tag, Word};
    let element = objects!(
        element,
        InnerParagraph => Paragraph, false;
        AroundParagraph => Paragraph, true;
        InnerTag => Tag, false;
        AroundTag => Tag, true;
        InnerWord => Word, false;
        AroundWord => Word, true;
        InnerBigWord => BigWord, false;
        AroundBigWord => BigWord, true;
        InnerDoubleQuote => Quote('"'), false;
        AroundDoubleQuote => Quote('"'), true;
        InnerSingleQuote => Quote('\''), false;
        AroundSingleQuote => Quote('\''), true;
        InnerBacktick => Quote('`'), false;
        AroundBacktick => Quote('`'), true;
        InnerParen => Pair('(', ')'), false;
        AroundParen => Pair('(', ')'), true;
        InnerBrace => Pair('{', '}'), false;
        AroundBrace => Pair('{', '}'), true;
        InnerBracket => Pair('[', ']'), false;
        AroundBracket => Pair('[', ']'), true;
        InnerAngle => Pair('<', '>'), false;
        AroundAngle => Pair('<', '>'), true;
    );
    element
        .on_action(cx.listener(|this, _: &LineStart, window, cx| {
            // After a digit, 0 is one more.
            match this.vim.count {
                Some(_) => this.vim_count(0, cx),
                None => this.vim_move(Motion::LineStart, window, cx),
            }
        }))
        .on_action(cx.listener(|this, _: &HalfPageDown, window, cx| {
            this.vim_half_page(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &HalfPageUp, window, cx| {
            this.vim_half_page(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &PageForward, window, cx| {
            this.vim_page(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &PageBack, window, cx| {
            this.vim_page(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &WindowCommand, _, cx| {
            this.vim.count = None;
            this.vim.operator = None;
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &ScrollDown, window, cx| {
            this.vim_scroll(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ScrollUp, window, cx| {
            this.vim_scroll(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SearchForward, window, cx| {
            this.vim_search_start(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SearchBackward, window, cx| {
            this.vim_search_start(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SearchNext, window, cx| {
            this.vim_search_again(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SearchPrevious, window, cx| {
            this.vim_search_again(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SearchWord, window, cx| {
            this.vim_search_word(true, true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SearchWordBackward, window, cx| {
            this.vim_search_word(false, true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SearchText, window, cx| {
            this.vim_search_word(true, false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SearchTextBackward, window, cx| {
            this.vim_search_word(false, false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectMatch, window, cx| {
            this.vim_select_match(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectMatchBack, window, cx| {
            this.vim_select_match(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &OlderChange, window, cx| {
            this.vim_change_list(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &NewerChange, window, cx| {
            this.vim_change_list(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &InsertAgain, window, cx| {
            this.vim_insert_again(window, cx);
        }))
        .on_action(cx.listener(|this, _: &RepeatSubstitute, window, cx| {
            this.vim_repeat_substitute(false, window, cx);
        }))
        .on_action(
            cx.listener(|this, _: &RepeatSubstituteEverywhere, window, cx| {
                this.vim_repeat_substitute(true, window, cx);
            }),
        )
        .on_action(cx.listener(|this, _: &SetMark, _, cx| {
            this.vim_pend(Pending::SetMark, cx);
        }))
        .on_action(cx.listener(|this, _: &GoToMarkLine, _, cx| {
            this.vim_pend(Pending::MarkLine, cx);
        }))
        .on_action(cx.listener(|this, _: &GoToMark, _, cx| {
            this.vim_pend(Pending::Mark, cx);
        }))
        // The key after a command that takes a letter, before the editor sees it.
        .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
            if !this.vim_on(cx) {
                return;
            }
            if this.vim.pending.is_none() {
                // The first key of a sequence comes here, on its own, when no other follows in time.
                if gpui::Focusable::focus_handle(this.editor.read(cx), cx).is_focused(window) {
                    this.vim_ends_operator(cx);
                }
                return;
            }
            let keystroke = &event.keystroke;
            let modifiers = keystroke.modifiers;
            let shortcut = modifiers.control || modifiers.alt || modifiers.platform;
            if keystroke.key == "escape" || shortcut && this.vim_asked().is_some() {
                return;
            }
            let key = keystroke.key_char.clone().unwrap_or(keystroke.key.clone());
            if this.vim_pending_key(&key, window, cx) {
                cx.stop_propagation();
            }
        }))
        .on_action(cx.listener(|this, _: &IndentLine, window, cx| {
            this.vim_indent_line(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &OutdentLine, window, cx| {
            this.vim_indent_line(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SwapEnds, window, cx| {
            this.vim_swap_ends(window, cx);
        }))
        .on_action(cx.listener(|this, _: &PutAfter, window, cx| {
            this.vim_put(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &PutBefore, window, cx| {
            this.vim_put(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &PutAfterMoving, window, cx| {
            this.vim_put_as(false, true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &PutBeforeMoving, window, cx| {
            this.vim_put_as(true, true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &UseRegister, _, cx| {
            this.vim_pend_register(cx);
        }))
        .on_action(cx.listener(|this, _: &YankLines, window, cx| {
            if !this.vim_operate_lines(Operator::Yank, InBlock::Block, window, cx) {
                this.vim_yank(window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &Yank, window, cx| {
            this.vim_yank(window, cx);
        }))
        .on_action(cx.listener(|this, _: &Visual, window, cx| {
            this.vim_visual(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &VisualLine, window, cx| {
            this.vim_visual(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &VisualBlock, window, cx| {
            this.vim_visual_block(window, cx);
        }))
        .on_action(cx.listener(|this, _: &BlockInsertStart, window, cx| {
            this.vim_block_insert(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &BlockAppend, window, cx| {
            this.vim_block_insert(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Delete, window, cx| {
            this.vim_operator(Operator::Delete, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Change, window, cx| {
            this.vim_operator(Operator::Change, window, cx);
        }))
        .on_action(cx.listener(|this, _: &YankOperator, window, cx| {
            this.vim_operator(Operator::Yank, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Indent, window, cx| {
            this.vim_operator(Operator::Indent, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Outdent, window, cx| {
            this.vim_operator(Operator::Outdent, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Lowercase, window, cx| {
            this.vim_operator(Operator::Lowercase, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Uppercase, window, cx| {
            this.vim_operator(Operator::Uppercase, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ToggleCase, window, cx| {
            this.vim_operator(Operator::ToggleCase, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Comment, window, cx| {
            this.vim_operator(Operator::Comment, window, cx);
        }))
        .on_action(cx.listener(|this, _: &CommentLines, window, cx| {
            this.vim_operator(Operator::Comment, window, cx);
            this.vim_operator(Operator::Comment, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Reindent, window, cx| {
            this.vim_operator(Operator::Reindent, window, cx);
        }))
        .on_action(cx.listener(|this, _: &RecordMacro, _, cx| {
            this.vim_record_macro(cx);
        }))
        .on_action(cx.listener(|this, _: &PlayMacro, _, cx| {
            let count = this.vim.count.take();
            this.vim_pend(Pending::Play(count), cx);
        }))
        .on_action(cx.listener(|this, _: &ToggleCaseHere, window, cx| {
            this.vim_toggle_case(window, cx);
        }))
        .on_action(cx.listener(|this, _: &DeleteToEnd, window, cx| {
            if this.vim_operate_lines(Operator::Delete, InBlock::ToEnd, window, cx) {
                return;
            }
            this.vim_operator(Operator::Delete, window, cx);
            if this.vim.operator.is_some() {
                this.vim_move(Motion::LineEnd, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ChangeToEnd, window, cx| {
            if this.vim_operate_lines(Operator::Change, InBlock::ToEnd, window, cx) {
                return;
            }
            this.vim_operator(Operator::Change, window, cx);
            if this.vim.operator.is_some() {
                this.vim_move(Motion::LineEnd, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &FindForward, _, cx| {
            this.vim_find_start(true, false, cx);
        }))
        .on_action(cx.listener(|this, _: &FindBackward, _, cx| {
            this.vim_find_start(false, false, cx);
        }))
        .on_action(cx.listener(|this, _: &TillForward, _, cx| {
            this.vim_find_start(true, true, cx);
        }))
        .on_action(cx.listener(|this, _: &TillBackward, _, cx| {
            this.vim_find_start(false, true, cx);
        }))
        .on_action(cx.listener(|this, _: &RepeatFind, window, cx| {
            this.vim_find_again(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &RepeatFindBack, window, cx| {
            this.vim_find_again(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ScreenTop, window, cx| {
            this.vim_screen_line(std::cmp::Ordering::Less, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ScreenMiddle, window, cx| {
            this.vim_screen_line(std::cmp::Ordering::Equal, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ScreenBottom, window, cx| {
            this.vim_screen_line(std::cmp::Ordering::Greater, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ScrollCursorCenter, _, cx| {
            this.vim_scroll_cursor(std::cmp::Ordering::Equal, cx);
        }))
        .on_action(cx.listener(|this, _: &ScrollCursorTop, _, cx| {
            this.vim_scroll_cursor(std::cmp::Ordering::Less, cx);
        }))
        .on_action(cx.listener(|this, _: &ScrollCursorBottom, _, cx| {
            this.vim_scroll_cursor(std::cmp::Ordering::Greater, cx);
        }))
        .on_action(cx.listener(|this, _: &CloseFold, window, cx| {
            this.vim_fold(Fold::Close, window, cx);
        }))
        .on_action(cx.listener(|this, _: &OpenFold, window, cx| {
            this.vim_fold(Fold::Open, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ToggleFold, window, cx| {
            this.vim_fold(Fold::Toggle, window, cx);
        }))
        .on_action(cx.listener(|this, _: &CloseAllFolds, window, cx| {
            this.vim_fold(Fold::CloseAll, window, cx);
        }))
        .on_action(cx.listener(|this, _: &OpenAllFolds, window, cx| {
            this.vim_fold(Fold::OpenAll, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ExCommand, window, cx| {
            this.vim_ex_start(window, cx);
        }))
        .on_action(cx.listener(|this, _: &NormalOnce, _, cx| {
            this.vim_normal_once(cx);
        }))
        .on_action(cx.listener(|this, _: &InsertRegister, _, cx| {
            this.vim_await_register(cx);
        }))
        .on_action(cx.listener(|this, _: &InsertCursorWord, window, cx| {
            this.vim_box_word(window, cx);
        }))
        // The box's own keys, which the line's and the new name's go without.
        .on_action(
            cx.listener(|this, _: &TypedBefore, window, cx| match this.vim.typing {
                Some(_) => this.vim_typed_before(true, window, cx),
                None => cx.propagate(),
            }),
        )
        .on_action(
            cx.listener(|this, _: &TypedAfter, window, cx| match this.vim.typing {
                Some(_) => this.vim_typed_before(false, window, cx),
                None => cx.propagate(),
            }),
        )
        .on_action(
            cx.listener(|this, _: &CompletePath, window, cx| match this.vim.typing {
                Some(_) => this.vim_complete(false, window, cx),
                None => cx.propagate(),
            }),
        )
        .on_action(cx.listener(
            |this, _: &CompletePathBack, window, cx| match this.vim.typing {
                Some(_) => this.vim_complete(true, window, cx),
                None => cx.propagate(),
            },
        ))
        // Backspace in an empty box closes it, as in vim.
        .on_action(cx.listener(|this, _: &Backspace, window, cx| {
            if this.vim.typing.is_none() || !this.vim_search.read(cx).value().is_empty() {
                return cx.propagate();
            }
            this.vim_escape(window, cx);
        }))
        .on_action(cx.listener(|this, _: &GoToFile, window, cx| {
            this.vim_go_to_file(window, cx);
        }))
        .on_action(cx.listener(|this, _: &SaveAndClose, window, cx| {
            this.vim_do(vim::Ex::WriteQuit { force: false }, window, cx);
        }))
        .on_action(cx.listener(|this, _: &CloseUnsaved, window, cx| {
            this.vim_do(vim::Ex::Quit { force: true }, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ReselectVisual, window, cx| {
            this.vim_reselect(window, cx);
        }))
        .on_action(cx.listener(|this, _: &Undo, window, cx| {
            this.vim_undo(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Redo, window, cx| {
            this.vim_undo(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Repeat, window, cx| {
            this.vim_repeat(window, cx);
        }))
        .on_action(cx.listener(|this, _: &DeleteChar, window, cx| {
            this.vim_delete_char(false, false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &DeleteCharBefore, window, cx| {
            if !this.vim_operate_lines(Operator::Delete, InBlock::Block, window, cx) {
                this.vim_delete_char(true, false, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ChangeChar, window, cx| {
            this.vim_delete_char(false, true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ChangeLine, window, cx| {
            if !this.vim_operate_lines(Operator::Change, InBlock::Lines, window, cx) {
                this.vim_change_line(window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ReplaceChar, _, cx| {
            let count = this.vim.count.take();
            this.vim.operator = None;
            this.vim.pending = Some(Pending::Replace(count));
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &OpenBelow, window, cx| {
            this.vim_open_line(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &OpenAbove, window, cx| {
            this.vim_open_line(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &AppendAtEnd, window, cx| {
            this.vim_insert_at(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &InsertAtStart, window, cx| {
            this.vim_insert_at(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &JoinLines, window, cx| {
            this.vim_join(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &JoinLinesAsIs, window, cx| {
            this.vim_join(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Increment, window, cx| {
            this.vim_increment(1, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Decrement, window, cx| {
            this.vim_increment(-1, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Insert, window, cx| {
            this.vim_insert(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Append, window, cx| {
            this.vim_insert(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ReplaceMode, window, cx| {
            if !this.vim_operate_lines(Operator::Change, InBlock::Lines, window, cx) {
                this.vim_replace_mode(window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ReplaceBackspace, window, cx| {
            this.vim_replace_backspace(window, cx);
        }))
        .on_action(cx.listener(|this, _: &Normal, window, cx| {
            if !this.escape_closes(window, cx) {
                this.vim_escape(window, cx);
            }
        }))
        // The editor takes escape first; it leaves insert mode too.
        .capture_action(cx.listener(|this, _: &Escape, window, cx| {
            // Those are closed by their own.
            if this.find_bar_focused(window, cx) || this.picker.contains_focused(window, cx) {
                return;
            }
            if this.escape_closes(window, cx) {
                cx.stop_propagation();
            } else if this.vim_on(cx) {
                this.vim_escape(window, cx);
            }
        }))
}

/// Types the keys of `@` and `.` while `typing` is the one held for them, each once what the one
/// before it did is done: entering a search or an ex command does it after its key, and what that
/// starts comes after it too. They go to the file shown by then, `view`'s at first, and end where
/// they would go to something else, whose keys mean other things.
fn type_played(
    view: gpui::WeakEntity<CodeView>,
    typing: Rc<()>,
    window: &mut Window,
    cx: &mut App,
) {
    window.defer(cx, move |window, cx| {
        window.defer(cx, move |window, cx| {
            let of = window.window_handle();
            let shown = cx
                .try_global::<crate::instance::Instance>()
                .and_then(|instance| instance.windows.iter().find(|w| w.handle == of))
                .and_then(|w| w.workspace.read(cx).active_view()?.code().cloned())
                .or_else(|| view.upgrade());
            let heard = shown.is_some_and(|view| view.read(cx).vim_hears(window, cx));
            let shared = cx.global_mut::<Shared>();
            if shared.typing.as_ptr() != Rc::as_ptr(&typing) {
                return;
            }
            if !heard {
                shared.played.clear();
            }
            let Some(key) = next_key(&mut shared.played) else {
                return;
            };
            window.dispatch_keystroke(key, cx);
            type_played(view, typing, window, cx);
        });
    });
}

/// The next key `@` or `.` types, of `played`.
fn next_key(played: &mut Vec<Played>) -> Option<gpui::Keystroke> {
    while played.pop_if(|played| played.done()).is_some() {}
    let played = played.last_mut()?;
    if played.next == played.keys.len() {
        played.next = 0;
        played.times -= 1;
    }
    played.next += 1;
    played.keys.get(played.next - 1).cloned()
}

/// The byte of `text` after what replace mode typed from byte `start` on, `replaced`; `None` when
/// that was not typed there in one go.
fn typed_through(text: &str, start: usize, replaced: &[Replaced]) -> Option<usize> {
    // Where the next character was typed: past an indentation that a line break got, or in it.
    let mut next = start..start;
    for typed in replaced {
        if !(next.start..=next.end).contains(&typed.at) {
            return None;
        }
        let rest = text.get(typed.at..)?;
        let end = typed.at + rest.chars().next()?.len_utf8();
        let indent = match typed.line_break {
            true => &text[end..text.len() - text[end..].trim_start_matches([' ', '\t']).len()],
            false => "",
        };
        next = end..end + indent.len();
    }
    Some(next.end)
}

/// Where to scroll `editor` to for `offset` to be in view: as little as shows it, or not at all.
pub(crate) fn scroll_to_show(editor: &EditorState, offset: usize) -> gpui::Point<gpui::Pixels> {
    let mut shown = editor.scroll_offset();
    let Some(height) = editor.line_height() else {
        return shown;
    };
    let viewport = editor.input_bounds();
    let row = editor.display_map().offset_to_display_row(offset, false);
    let above = -(height * row as f32);
    let below = above + (viewport.size.height - height).max(gpui::px(0.));
    shown.y = shown.y.clamp(above, below).min(gpui::px(0.));
    // Only a line that is drawn has columns to scroll to.
    if let Some(at) = editor.range_to_bounds(&(offset..offset)) {
        let left = viewport.left() + editor.line_number_width() + height;
        let right = viewport.right() - height;
        if at.left() < left {
            shown.x = (shown.x + left - at.left()).min(gpui::px(0.));
        } else if at.left() > right {
            shown.x += right - at.left();
        }
    }
    shown
}

/// `keys`, a change as typed, with `count` in place of its counts: the one before it (which a
/// `"x` register may come before or after) and the one after its operator (`d3w`, `gU2w`).
pub fn with_count(keys: &[gpui::Keystroke], count: usize) -> Vec<gpui::Keystroke> {
    let plain = |k: &gpui::Keystroke| k.modifiers == gpui::Modifiers::default();
    let digit = |k: &gpui::Keystroke, first: bool| {
        plain(k)
            && k.key.len() == 1
            && k.key
                .chars()
                .all(|c| c.is_ascii_digit() && !(first && c == '0'))
    };
    // The first key from `i` on that is not one of a count.
    let past_count = |mut i: usize| {
        let mut first = true;
        while keys.get(i).is_some_and(|k| digit(k, first)) {
            (i, first) = (i + 1, false);
        }
        i
    };
    let mut out = Vec::new();
    let mut i = past_count(0);
    if keys.len() > i + 1 && plain(&keys[i]) && keys[i].key == "\"" {
        out.extend_from_slice(&keys[i..i + 2]);
        i = past_count(i + 2);
    }
    const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
    for c in count.to_string().chars() {
        let digit = DIGITS[c.to_digit(10).unwrap_or(0) as usize];
        out.extend(gpui::Keystroke::parse(digit).ok());
    }
    // An operator's own count goes. Other commands take text (`i10`, `r3`).
    let key = |i: usize| keys.get(i).map_or("", |k| k.key.as_str());
    let command = match key(i) {
        "d" | "c" | "<" | ">" | "=" if plain(&keys[i]) => 1,
        "g" if plain(&keys[i]) && matches!(key(i + 1), "u" | "~" | "c") => 2,
        _ => 0,
    };
    out.extend_from_slice(&keys[i..i + command]);
    if command > 0 {
        i = past_count(i + command);
    }
    out.extend_from_slice(&keys[i..]);
    out
}

/// The byte of `text` at `spot`, at most the end of its line.
fn spot_byte(text: &str, (line, column): Spot) -> usize {
    vim::line_byte(text, line, column).unwrap_or(text.len())
}

/// The last line of `text` (from 0) to go to: not the empty one after a final line break,
/// which vim does not count as a line.
pub(crate) fn last_line(text: &str) -> usize {
    text.lines().count().saturating_sub(1)
}
