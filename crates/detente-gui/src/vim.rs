//! Vim mode in code views (WORKSP-12): with the `vim` setting on, a code view is in normal
//! mode, where keys move the cursor, until a key enters insert mode.

use detente_core::vim::{self, Motion};
use gpui::component::input::{Escape, GoToDefinition, Position};
use gpui::{App, Context, KeyBinding, Window, actions, prelude::*};

use crate::code::CodeView;

/// The key context of a code view in normal mode, beside [`crate::CODE_CONTEXT`].
pub const NORMAL_CONTEXT: &str = "VimNormal";
/// The key context of a code view in insert mode.
pub const INSERT_CONTEXT: &str = "VimInsert";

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
        /// Move down half the lines in view, or the count (`ctrl-d`).
        HalfPageDown,
        /// Move up half the lines in view, or the count (`ctrl-u`).
        HalfPageUp,
        /// Enter insert mode at the cursor (`i`).
        Insert,
        /// Enter insert mode after the cursor (`a`).
        Append,
        /// Return to normal mode (`escape`).
        Normal,
        /// Start or extend the count of the next motion (`1` to `9`).
        Count1,
        Count2,
        Count3,
        Count4,
        Count5,
        Count6,
        Count7,
        Count8,
        Count9,
    ]
);

/// The default bindings of the vim actions.
pub fn bindings() -> Vec<KeyBinding> {
    let normal = Some(NORMAL_CONTEXT);
    vec![
        KeyBinding::new("h", Left, normal),
        KeyBinding::new("j", Down, normal),
        KeyBinding::new("k", Up, normal),
        KeyBinding::new("l", Right, normal),
        KeyBinding::new("w", NextWord, normal),
        KeyBinding::new("b", PreviousWord, normal),
        KeyBinding::new("e", WordEnd, normal),
        KeyBinding::new("0", LineStart, normal),
        KeyBinding::new("^", FirstNonBlank, normal),
        KeyBinding::new("$", LineEnd, normal),
        KeyBinding::new("g g", FileStart, normal),
        KeyBinding::new("shift-g", FileEnd, normal),
        KeyBinding::new("}", ParagraphForward, normal),
        KeyBinding::new("{", ParagraphBack, normal),
        KeyBinding::new("%", MatchingBracket, normal),
        KeyBinding::new("ctrl-d", HalfPageDown, normal),
        KeyBinding::new("ctrl-u", HalfPageUp, normal),
        KeyBinding::new("g d", GoToDefinition, normal),
        // Jumps are the view's locations to go back to (WORKSP-6).
        KeyBinding::new("ctrl-o", crate::GoBack, normal),
        KeyBinding::new("ctrl-i", crate::GoForward, normal),
        KeyBinding::new("i", Insert, normal),
        KeyBinding::new("a", Append, normal),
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

/// A code view's vim state.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Vim {
    /// Whether the view is in insert mode rather than normal mode.
    pub insert: bool,
    /// The count typed for the next motion.
    pub count: Option<usize>,
}

/// The lines `ctrl-d` and `ctrl-u` move before the view has been laid out.
const HALF_PAGE: usize = 10;

/// The largest count taken; further digits are dropped.
const MAX_COUNT: usize = 99_999;

impl CodeView {
    /// Whether the view is modal: the `vim` setting is on.
    pub fn vim_on(&self, cx: &App) -> bool {
        crate::settings::settings(cx).vim
    }

    /// Whether keys are commands rather than text: vim mode is on and the view is not in
    /// insert mode.
    pub fn vim_normal(&self, cx: &App) -> bool {
        self.vim_on(cx) && !self.vim.insert
    }

    /// The view's key contexts.
    pub(crate) fn key_contexts(&self, cx: &App) -> String {
        match (self.vim_on(cx), self.vim.insert) {
            (false, _) => crate::CODE_CONTEXT.to_owned(),
            (true, false) => format!("{} {NORMAL_CONTEXT}", crate::CODE_CONTEXT),
            (true, true) => format!("{} {INSERT_CONTEXT}", crate::CODE_CONTEXT),
        }
    }

    /// The mode, as the status line names it, when vim mode is on.
    pub fn vim_mode(&self, cx: &App) -> Option<&'static str> {
        self.vim_on(cx).then_some(match self.vim.insert {
            true => "INSERT",
            false => "NORMAL",
        })
    }

    /// Moves the cursor by `motion`, as many times as the count typed.
    pub fn vim_move(&mut self, motion: Motion, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.vim.count.take();
        let (text, at) = {
            let editor = self.editor.read(cx);
            (editor.value().to_string(), editor.cursor())
        };
        let to = vim::apply(&text, at, motion, count);
        if motion.is_jump() && to != at {
            let here = self.here(cx);
            self.back.push(here);
            self.forward.clear();
        }
        self.vim_go(&text, to, window, cx);
    }

    /// Moves the cursor half the lines in view, or the count typed, down or up.
    pub fn vim_half_page(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.vim.count.is_none() {
            let rows = self.editor.read(cx).visible_row_range();
            let half = rows.map_or(0, |rows| rows.len() / 2);
            self.vim.count = Some(match half {
                0 => HALF_PAGE,
                half => half,
            });
        }
        let motion = match down {
            true => Motion::Down,
            false => Motion::Up,
        };
        self.vim_move(motion, window, cx);
    }

    /// Puts the cursor at byte `to` of `text`, the editor's.
    fn vim_go(&mut self, text: &str, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let before = &text[..to.min(text.len())];
        let line = before.matches('\n').count();
        let start = before.rfind('\n').map_or(0, |newline| newline + 1);
        let character = before[start..].encode_utf16().count();
        let at = Position::new(line as u32, character as u32);
        self.editor
            .update(cx, |state, cx| state.set_cursor_position(at, window, cx));
        cx.notify();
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
        self.vim.count = None;
        if self.rev.is_some() {
            self.status = "a revision's file is read-only".into();
            cx.notify();
            return;
        }
        if append {
            let (text, at) = {
                let editor = self.editor.read(cx);
                (editor.value().to_string(), editor.cursor())
            };
            let next = text[at.min(text.len())..].chars().next();
            if let Some(c) = next.filter(|c| *c != '\n') {
                self.vim_go(&text, at + c.len_utf8(), window, cx);
            }
        }
        self.vim.insert = true;
        cx.notify();
    }

    /// Returns to normal mode, with the cursor on the character before it as vim leaves it.
    pub fn vim_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vim.count = None;
        if !self.vim.insert {
            return;
        }
        self.vim.insert = false;
        self.vim_move(Motion::Left, window, cx);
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
    );
    let element = counts!(
        element,
        Count1 => 1, Count2 => 2, Count3 => 3, Count4 => 4, Count5 => 5,
        Count6 => 6, Count7 => 7, Count8 => 8, Count9 => 9,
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
        .on_action(cx.listener(|this, _: &Insert, window, cx| {
            this.vim_insert(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Append, window, cx| {
            this.vim_insert(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Normal, window, cx| {
            this.vim_escape(window, cx);
        }))
        // The editor takes escape first; it leaves insert mode too.
        .capture_action(cx.listener(|this, _: &Escape, window, cx| {
            if this.vim_on(cx) {
                this.vim_escape(window, cx);
            }
        }))
}
