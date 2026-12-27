//! Edits of the whole lines the cursors are in, and cutting and copying them when nothing is
//! selected (NAVIGA-9).

use detente_core::brackets;
use detente_core::lines::{CommentStyle, LineEdit, comment_style, edit, texts};
use detente_core::vim::visual_range;
use gpui::component::input::{Copy, Cut, Paste};
use gpui::{ClipboardItem, Context, Div, Focusable, InteractiveElement, Window};

use super::CodeView;
use super::refactor::changed_span;
use crate::vim::{Selecting, scroll_to_show};

/// The lines cut or copied last with nothing selected, those of each cursor. While they are what
/// the clipboard has, pasting puts them above the cursor's line.
struct Taken(Vec<String>);

impl gpui::Global for Taken {}

impl CodeView {
    /// The actions on whole lines.
    pub(super) fn line_edits(&self, view: Div, cx: &mut Context<Self>) -> Div {
        // Before the editor types the key.
        view.capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
            let modifiers = event.keystroke.modifiers;
            let shortcut = modifiers.control || modifiers.alt || modifiers.platform;
            let typed = event.keystroke.key_char.as_ref();
            let mut typed = typed.map_or("", |typed| typed).chars();
            if let (Some(closer), None, false) = (typed.next(), typed.next(), shortcut)
                && this.close_on_own_line(closer, window, cx)
            {
                cx.stop_propagation();
            }
        }))
        .on_action(cx.listener(|this, _: &crate::ToggleComment, window, cx| {
            if let Some(style) = this.comments_with(cx) {
                this.edit_lines(LineEdit::Comment(style), window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &crate::MoveLinesUp, window, cx| {
            this.edit_lines(LineEdit::MoveUp, window, cx);
        }))
        .on_action(cx.listener(|this, _: &crate::MoveLinesDown, window, cx| {
            this.edit_lines(LineEdit::MoveDown, window, cx);
        }))
        .on_action(
            cx.listener(|this, _: &crate::DuplicateLinesUp, window, cx| {
                this.edit_lines(LineEdit::DuplicateUp, window, cx);
            }),
        )
        .on_action(
            cx.listener(|this, _: &crate::DuplicateLinesDown, window, cx| {
                this.edit_lines(LineEdit::DuplicateDown, window, cx);
            }),
        )
        .on_action(cx.listener(|this, _: &crate::DeleteLines, window, cx| {
            this.edit_lines(LineEdit::Delete, window, cx);
        }))
        // The editor takes these first, and does nothing with nothing selected.
        .capture_action(cx.listener(|this, _: &Cut, window, cx| {
            if this.read_only().is_none() && this.take_lines(window, cx) {
                this.edit_lines(LineEdit::Delete, window, cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &Copy, window, cx| {
            if this.take_lines(window, cx) {
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &Paste, window, cx| {
            if this.put_lines(window, cx) {
                cx.stop_propagation();
            }
        }))
    }

    /// What the shown file's lines are commented with. `None`, said in the status, when that is
    /// not known.
    pub(crate) fn comments_with(&mut self, cx: &mut Context<Self>) -> Option<CommentStyle> {
        let style = comment_style(&self.location.path);
        if style.is_none() {
            self.status = format!("no comment known for {}", self.location.path.display());
            cx.notify();
        }
        style
    }

    /// Whether what is typed goes to the shown text: it is shown as such, and no box of the view
    /// has the focus.
    pub(super) fn types_text(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.shows_text() && self.editor.read(cx).focus_handle(cx).is_focused(window)
    }

    /// Types the closing bracket `closer` on a line without text where the one it closes starts, or
    /// goes behind the one that was added with that. False when it is typed as it is.
    fn close_on_own_line(
        &mut self,
        closer: char,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(closer, '}' | ')' | ']')
            || !self.types_text(window, cx)
            || self.vim_normal(cx)
            || self.vim.replacing.is_some()
            || self.read_only().is_some()
        {
            return false;
        }
        let editor = self.editor.read(cx);
        let selections = editor.selections();
        let [(selected, _)] = selections.as_slice() else {
            return false;
        };
        if !selected.is_empty() || !editor.is_editable() {
            return false;
        }
        let text = editor.text().to_string();
        let edit = brackets::typed(&text, selected.start, closer, self.closes_brackets);
        let Some(edit) = edit else {
            return false;
        };
        self.vim_closes_line(selected.start, &edit);
        self.replace_span(&text, edit.range, &edit.text, window, cx);
        self.editor.update(cx, |state, cx| {
            state.set_selected_range_with_direction(edit.cursor..edit.cursor, false, cx);
        });
        cx.notify();
        true
    }

    /// Whether the file is shown as text, and not drawn or named as unreadable in its place.
    pub(super) fn shows_text(&self) -> bool {
        self.unreadable.is_none() && self.drawn.is_none() && !self.previewing()
    }

    /// Does `how` to the lines the cursors are in, as one edit to undo. What is selected stays so,
    /// and a visual mode stays on.
    pub fn edit_lines(&mut self, how: LineEdit, window: &mut Window, cx: &mut Context<Self>) {
        if !self.types_text(window, cx) {
            return cx.propagate();
        }
        if let Some(why) = self.read_only() {
            self.status = why.into();
            return cx.notify();
        }
        let visual = self.vim_visual_now(cx);
        let editor = self.editor.read(cx);
        let before = editor.text().to_string();
        let selections = editor.selections();
        let cursor = visual.map_or(editor.cursor(), |visual| visual.head);
        let ranges: Vec<_> = match visual {
            Some(Selecting {
                anchor, head, line, ..
            }) => vec![visual_range(&before, anchor, head, line)],
            None => selections.iter().map(|(range, _)| range.clone()).collect(),
        };
        let Some(edited) = edit(&before, &ranges, how) else {
            return;
        };
        let (mut range, _) = changed_span(&before, &edited.text);
        if range.is_empty() {
            // Undoing one of no bytes leaves the cursor there. The editor keeps no lone `\r`.
            let after = &before[range.end..];
            range.end += match after.starts_with("\r\n") {
                true => 2,
                false => after.chars().next().map_or(0, char::len_utf8),
            };
        }
        let with = &edited.text[range.start..edited.text.len() - (before.len() - range.end)];
        self.vim_settle(cx);
        self.replace_span(&before, range, with, window, cx);
        if self.vim_normal(cx) {
            let visual = visual.filter(|_| how != LineEdit::Delete);
            let anchor = visual.map(|visual| edited.place(visual.anchor));
            self.vim_place(&edited.text, anchor, edited.place(cursor), window, cx);
            return;
        }
        let selections = selections.into_iter().map(|(range, reversed)| match how {
            LineEdit::Delete => {
                let cursor = if reversed { range.start } else { range.end };
                let at = edited.place(cursor);
                (at..at, false)
            }
            _ => (edited.selection(range), reversed),
        });
        self.editor.update(cx, |state, cx| {
            state.set_selections(selections.collect(), cx);
            let shown = scroll_to_show(state, state.cursor());
            state.set_scroll_offset(shown, cx);
        });
        cx.notify();
    }

    /// Copies the lines the cursors are in, when nothing is selected. False when something is, or
    /// the keys go elsewhere.
    fn take_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.types_text(window, cx) || self.vim_visual_now(cx).is_some() {
            return false;
        }
        let editor = self.editor.read(cx);
        let cursors: Vec<_> = (editor.selections().into_iter())
            .map(|(range, _)| range)
            .collect();
        if cursors.iter().any(|range| !range.is_empty()) {
            return false;
        }
        let taken = texts(&editor.text().to_string(), &cursors);
        cx.write_to_clipboard(ClipboardItem::new_string(taken.concat()));
        cx.set_global(Taken(taken));
        true
    }

    /// Puts the lines [`Self::take_lines`] took above the cursors' lines, when nothing is selected
    /// and the clipboard still has them. False otherwise.
    fn put_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let editor = self.editor.read(cx);
        let selected = editor
            .selections()
            .iter()
            .any(|(range, _)| !range.is_empty());
        if selected || !editor.is_editable() || !self.types_text(window, cx) {
            return false;
        }
        let taken = match cx.try_global::<Taken>() {
            Some(taken) => taken.0.clone(),
            None => return false,
        };
        let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
        if clipboard != Some(taken.concat()) {
            return false;
        }
        self.edit_lines(LineEdit::PutAbove(&taken), window, cx);
        true
    }
}
