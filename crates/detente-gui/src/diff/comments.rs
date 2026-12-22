//! The user's comments on a pull request edited and deleted, and reactions to its comments: those
//! of its review threads and its top-level ones (REVIEW-5).

use detente_core::github::{CommentKind, Event, REACTIONS, Reaction};
use gpui::component::Sizable;
use gpui::component::button::{Button, ButtonVariants};
use gpui::{AnyElement, App, Context, Window};

use super::DiffView;
use crate::comments::{self, Act, Comments, Found, Open, flip};

impl Comments for DiffView {
    fn act(&mut self, act: Act, panel: bool, window: &mut Window, cx: &mut Context<Self>) {
        let result = match act {
            Act::Edit(id) => self.edit_comment(Some(&id), panel, window, cx),
            Act::CancelEdit => self.edit_comment(None, panel, window, cx),
            Act::SaveEdit => self.save_edit(window, cx),
            Act::AskDelete(id) => {
                self.ask_delete(id.as_deref(), cx);
                Ok(())
            }
            Act::Delete(id) => self.delete_comment(&id, cx),
            Act::Pick(id) => {
                self.toggle_reactions(&id, cx);
                Ok(())
            }
            Act::React(id, content) => self.toggle_reaction(&id, &content, cx),
        };
        self.report(result, cx);
    }
}

impl DiffView {
    fn find_comment(&mut self, id: &str) -> Option<Found<'_>> {
        let pull = self.pull.as_mut()?;
        for thread in &mut pull.threads {
            if let Some(c) = thread.comments.iter_mut().find(|c| c.id == id) {
                return Some(Found {
                    kind: CommentKind::Review,
                    can_edit: c.can_edit,
                    can_delete: c.can_delete,
                    body: &mut c.body,
                    reactions: &mut c.reactions,
                });
            }
        }
        comments::find(&mut pull.timeline, id)
    }

    /// Opens the box editing comment `id`, holding its text: in the conversation panel when
    /// `panel`, else under its thread's lines. `None` closes it.
    pub fn edit_comment(
        &mut self,
        id: Option<&str>,
        panel: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(id) = id else {
            self.pr.editing = None;
            self.lay_out();
            self.refocus(window, cx);
            cx.notify();
            return Ok(());
        };
        let found = self
            .find_comment(id)
            .ok_or_else(|| format!("no comment {id}"))?;
        if !found.can_edit {
            return Err("GitHub does not let you edit that comment".into());
        }
        let body = found.body.clone();
        self.pr.editing = Some((id.to_owned(), panel));
        self.pr.edit.update(cx, |state, cx| {
            state.set_value(body, window, cx);
            state.focus(window, cx);
        });
        self.lay_out();
        cx.notify();
        Ok(())
    }

    /// Whether a comment is being edited and its box does not hold the comment's text.
    pub(super) fn unsaved_edit(&self, cx: &App) -> bool {
        let (Some((id, _)), Some(pull)) = (&self.pr.editing, &self.pull) else {
            return false;
        };
        let reviews = pull.threads.iter().flat_map(|t| &t.comments);
        let mut bodies = reviews
            .map(|c| (&c.id, &c.body))
            .chain(pull.timeline.iter().filter_map(|item| match &item.event {
                Event::Comment { id, body, .. } => Some((id, body)),
                _ => None,
            }));
        let text = self.edit_text(cx);
        !bodies.any(|(c, body)| c == id && body.trim() == text.trim())
    }

    /// The text in the box editing a comment.
    pub fn edit_text(&self, cx: &App) -> String {
        self.pr.edit.read(cx).value().to_string()
    }

    /// Sets the text in the box editing a comment.
    pub fn set_edit_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.pr
            .edit
            .update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
    }

    /// Sends the edit box's text as its comment's, as the user. Once GitHub has it, the comment
    /// shows it and, unless more was typed meanwhile, the box closes; when GitHub refuses, the
    /// box keeps the text and the error is shown.
    pub fn save_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let (id, _) = self
            .pr
            .editing
            .clone()
            .ok_or("no comment is being edited")?;
        let body = self.edit_text(cx).trim().to_owned();
        if body.is_empty() {
            return Err("the comment is empty: delete it instead".into());
        }
        let kind = self
            .find_comment(&id)
            .ok_or_else(|| format!("no comment {id}"))?
            .kind;
        self.sending = true;
        self.pr.sync_error = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let (sent_id, sent_body) = (id.clone(), body.clone());
        let sent = crate::busy::spawn("Saving comment...", cx, async move {
            connect.client()?.edit_comment(kind, &sent_id, &sent_body)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                this.sending = false;
                match result {
                    Ok(()) => {
                        if let Some(found) = this.find_comment(&id) {
                            *found.body = body.clone();
                        }
                        let open = this.pr.editing.as_ref().is_some_and(|(e, _)| *e == id);
                        if open && this.edit_text(cx).trim() == body {
                            this.pr.editing = None;
                            this.refocus(window, cx);
                        }
                        this.lay_out();
                    }
                    Err(error) => {
                        this.pr.sync_error = Some(format!("could not edit the comment: {error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Asks to confirm deleting comment `id` (its Delete button then deletes it), or stops
    /// asking with `None`.
    pub fn ask_delete(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        self.pr.deleting = id.map(str::to_owned);
        cx.notify();
    }

    /// Deletes comment `id` on GitHub, as the user. Once GitHub has done it, the comment goes
    /// here too, with its thread when it was the thread's only one; when GitHub refuses, the
    /// error is shown.
    pub fn delete_comment(&mut self, id: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let found = self
            .find_comment(id)
            .ok_or_else(|| format!("no comment {id}"))?;
        if !found.can_delete {
            return Err("GitHub does not let you delete that comment".into());
        }
        let kind = found.kind;
        self.pr.deleting = None;
        self.pr.sync_error = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let (id, sent_id) = (id.to_owned(), id.to_owned());
        let sent = crate::busy::spawn("Deleting comment...", cx, async move {
            connect.client()?.delete_comment(kind, &sent_id)
        });
        cx.spawn(async move |this, cx| {
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.forget_comment(&id),
                    Err(error) => {
                        this.pr.sync_error = Some(format!("could not delete the comment: {error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Takes comment `id` out of the pull request, with a thread it leaves empty.
    fn forget_comment(&mut self, id: &str) {
        if self.pr.editing.as_ref().is_some_and(|(e, _)| e == id) {
            self.pr.editing = None;
        }
        if self.pr.reacting.as_deref() == Some(id) {
            self.pr.reacting = None;
        }
        let Some(pull) = self.pull.as_mut() else {
            return;
        };
        pull.timeline
            .retain(|item| !matches!(&item.event, Event::Comment { id: c, .. } if c == id));
        let emptied = pull
            .threads
            .iter()
            .position(|t| t.comments.len() == 1 && t.comments[0].id == id);
        for thread in &mut pull.threads {
            thread.comments.retain(|c| c.id != id);
        }
        if let Some(index) = emptied {
            pull.threads.remove(index);
            // The threads after it move up one.
            match self.pr.replying {
                Some(r) if r == index => {
                    self.pr.replying = None;
                    self.pr.reply_in_panel = false;
                }
                Some(r) if r > index => self.pr.replying = Some(r - 1),
                _ => {}
            }
        }
        self.lay_out();
    }

    /// Opens the reactions to choose from under comment `id`, or closes them.
    pub fn toggle_reactions(&mut self, id: &str, cx: &mut Context<Self>) {
        self.pr.reacting = match self.pr.reacting.as_deref() {
            Some(open) if open == id => None,
            _ => Some(id.to_owned()),
        };
        cx.notify();
    }

    /// Adds the user's reaction `content` (one of [`REACTIONS`]' names) to comment `id`, or
    /// takes it away when they have it, here and then on GitHub. When GitHub refuses, it goes
    /// back and the error is shown.
    pub fn toggle_reaction(
        &mut self,
        id: &str,
        content: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !REACTIONS.iter().any(|(name, _)| *name == content) {
            return Err(format!("no reaction {content}"));
        }
        let found = self
            .find_comment(id)
            .ok_or_else(|| format!("no comment {id}"))?;
        let add = !found
            .reactions
            .iter()
            .any(|r| r.content == content && r.viewer);
        flip(found.reactions, content, add);
        self.pr.reacting = None;
        self.pr.sync_error = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let (id, content) = (id.to_owned(), content.to_owned());
        let (sent_id, sent_content) = (id.clone(), content.clone());
        let sent = crate::busy::spawn("Saving the reaction...", cx, async move {
            connect.client()?.react(&sent_id, &sent_content, add)
        });
        cx.spawn(async move |this, cx| {
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    if let Some(found) = this.find_comment(&id) {
                        flip(found.reactions, &content, !add);
                    }
                    let what = if add {
                        "react"
                    } else {
                        "take the reaction away"
                    };
                    this.pr.sync_error = Some(format!("could not {what}: {error}"));
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// What is open on the pull request's comments.
    fn open_comments(&self) -> Open<'_> {
        Open {
            page: self.pull.as_ref().map_or("", |pull| &pull.url),
            editing: (self.pr.editing.as_ref()).map(|(id, panel)| (id.as_str(), *panel)),
            edit: &self.pr.edit,
            saving: self.sending,
            deleting: self.pr.deleting.as_deref(),
            reacting: self.pr.reacting.as_deref(),
        }
    }

    /// Comment `id`'s body: `body`, or the box editing it while that is open here (in the
    /// conversation panel when `panel`).
    pub(super) fn comment_body(
        &self,
        id: &str,
        panel: bool,
        body: AnyElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let editing = self.pr.editing.as_ref().is_some_and(|(e, _)| e == id);
        let suggest = (editing && self.takes_suggestion_in_edit()).then(|| {
            Button::new("suggest-edit")
                .ghost()
                .small()
                .label("Suggest")
                .tooltip("Add a suggested change of these lines")
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    let result = this.suggest_in_edit(window, cx);
                    this.report(result, cx);
                }))
        });
        comments::body(&self.open_comments(), id, panel, body, suggest, cx)
    }

    /// Whether the comment being edited is a thread's that a suggestion could be added to.
    fn takes_suggestion_in_edit(&self) -> bool {
        self.edited_thread()
            .is_some_and(|index| self.lines_to_suggest_on(index).is_ok())
    }

    /// Comment `id`'s reactions and the buttons to react, edit, and delete it, then `extra`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn comment_footer(
        &self,
        id: &str,
        can_edit: bool,
        can_delete: bool,
        reactions: &[Reaction],
        panel: bool,
        extra: Option<Button>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let open = self.open_comments();
        comments::footer(&open, id, can_edit, can_delete, reactions, panel, extra, cx)
    }
}
