//! What is written in the boxes of a pull request, kept as it is typed ([`crate::unsent`]).

use detente_core::unsent::{CommentEdit, PullText, TextsEdit, Unsent};

use super::*;

impl DiffView {
    /// Keeps what the boxes of the pull request hold, and stops once the view is gone.
    pub(super) fn watch_unsent(&self, cx: &mut Context<Self>) {
        for text in [
            &self.pr.reply,
            &self.pr.summary,
            &self.pr.comment,
            &self.pr.pull_description,
            &self.pr.edit,
            &self.draft,
        ] {
            cx.observe(text, |this, _, cx| this.keep_unsent(cx))
                .detach();
        }
        cx.observe(&self.pr.pull_title, |this, _, cx| this.keep_unsent(cx))
            .detach();
        let owner = cx.entity_id();
        cx.on_release(move |_, cx| crate::unsent::hold(owner, Vec::new(), cx))
            .detach();
    }

    pub(super) fn keep_unsent(&self, cx: &mut Context<Self>) {
        let Some(pull) = &self.pull else {
            return;
        };
        let mut text = PullText::new(pull.repository.clone(), pull.number);
        text.summary = self.summary_text(cx);
        text.comment = self.comment_text(cx);
        let draft = self.draft_text(cx);
        if !draft.trim().is_empty() {
            text.on_lines = Some((self.draft_on.clone(), draft));
            text.comment_on.clone_from(&self.draft_at);
        }
        text.replies = self.pr.replies.clone().into_iter().collect();
        let reply = self.reply_text(cx);
        if let Some(thread) = self.pr.replying.and_then(|i| pull.threads.get(i))
            && !reply.trim().is_empty()
        {
            text.replies.insert(thread.id.clone(), reply);
        }
        text.texts = self.unsaved_pull_edit(cx).then(|| TextsEdit {
            from: self.pr.pull_from.clone(),
            written: self.pull_written(cx),
        });
        let editing = self.pr.editing.as_ref().filter(|_| self.unsaved_edit(cx));
        text.edit = editing.map(|(id, panel)| CommentEdit {
            id: id.clone(),
            from: self.pr.edit_from.clone(),
            text: self.edit_text(cx),
            panel: *panel,
        });
        let now = match text.is_empty() {
            true => Vec::new(),
            false => vec![Unsent::Pull(text)],
        };
        crate::unsent::hold(cx.entity_id(), now, cx);
    }

    /// Puts back what a crash left in the boxes of the pull request, and says so.
    pub(super) fn take_unsent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pull) = &self.pull else {
            return;
        };
        let (repository, number) = (pull.repository.clone(), pull.number);
        let Some(text) = crate::unsent::take_pull(&repository, number, cx) else {
            return;
        };
        self.notice = Some(format!("back from before detente quit: {}", text.said()));
        self.pr.replies.extend(text.replies);
        self.set_summary_text(&text.summary, window, cx);
        self.set_comment_text(&text.comment, window, cx);
        if let Some((lines, draft)) = text.on_lines {
            (self.draft_on, self.draft_at) = (lines, text.comment_on);
            self.set_draft_text(&draft, window, cx);
            self.open_draft_again(cx);
        }
        if let Some(edit) = text.edit {
            self.pr.edit_from = edit.from;
            self.set_edit_text(&edit.text, window, cx);
            self.pr.editing = Some((edit.id, edit.panel));
            if edit.panel {
                self.show_conversation(true, window, cx);
            }
        }
        if let Some(TextsEdit { from, written }) = text.texts {
            self.pr.pull_from = from;
            (self.pr.pull_title).update(cx, |state, cx| state.set_value(written.title, window, cx));
            (self.pr.pull_description)
                .update(cx, |state, cx| state.set_value(written.body, window, cx));
            self.pr.editing_pull = true;
            self.show_conversation(true, window, cx);
        }
        self.lay_out();
        self.hold_edited(cx);
    }
}
