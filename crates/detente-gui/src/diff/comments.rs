//! The user's comments on a pull request edited and deleted, and reactions to its comments: those
//! of its review threads and its top-level ones (REVIEW-5).

use detente_core::github::{CommentKind, Event, REACTIONS, Reaction, reaction_emoji};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::Textarea;
use gpui::component::{Disableable, Icon, Selectable, Sizable, h_flex, v_flex};
use gpui::{AnyElement, App, ClickEvent, Context, ElementId, Window, prelude::*};

use super::DiffView;

/// A comment of the pull request, found by node id.
struct Found<'a> {
    kind: CommentKind,
    body: &'a mut String,
    reactions: &'a mut Vec<Reaction>,
    can_edit: bool,
    can_delete: bool,
}

/// Adds the viewer's reaction `content` to `reactions`, or takes it away, keeping them in
/// [`REACTIONS`]' order and leaving out kinds no one has.
pub fn flip(reactions: &mut Vec<Reaction>, content: &str, add: bool) {
    match reactions.iter().position(|r| r.content == content) {
        Some(i) => {
            let reaction = &mut reactions[i];
            if reaction.viewer == add {
                return;
            }
            reaction.viewer = add;
            if add {
                reaction.count += 1;
            } else {
                reaction.count = reaction.count.saturating_sub(1);
            }
            if reaction.count == 0 {
                reactions.remove(i);
            }
        }
        None if add => {
            reactions.push(Reaction {
                content: content.to_owned(),
                count: 1,
                viewer: true,
            });
            let order = |r: &Reaction| REACTIONS.iter().position(|(name, _)| *name == r.content);
            reactions.sort_by_key(order);
        }
        None => {}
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
        pull.timeline
            .iter_mut()
            .find_map(|item| match &mut item.event {
                Event::Comment {
                    id: comment,
                    body,
                    reactions,
                    can_edit,
                    can_delete,
                    ..
                } if comment == id => Some(Found {
                    kind: CommentKind::Issue,
                    can_edit: *can_edit,
                    can_delete: *can_delete,
                    body,
                    reactions,
                }),
                _ => None,
            })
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
        let (connect, writing) = super::writer(&self.pr.writes, cx);
        let (sent_id, sent_body) = (id.clone(), body.clone());
        let sent = cx
            .background_spawn(async move { connect.0()?.edit_comment(kind, &sent_id, &sent_body) });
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
        let (connect, writing) = super::writer(&self.pr.writes, cx);
        let (id, sent_id) = (id.to_owned(), id.to_owned());
        let sent = cx.background_spawn(async move { connect.0()?.delete_comment(kind, &sent_id) });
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
        let (connect, writing) = super::writer(&self.pr.writes, cx);
        let (id, content) = (id.to_owned(), content.to_owned());
        let (sent_id, sent_content) = (id.clone(), content.clone());
        let sent =
            cx.background_spawn(async move { connect.0()?.react(&sent_id, &sent_content, add) });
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

    /// Comment `id`'s body: `body`, or the box editing it while that is open here (in the
    /// conversation panel when `panel`).
    pub(super) fn comment_body(
        &self,
        id: &str,
        panel: bool,
        body: AnyElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let editing = self
            .pr
            .editing
            .as_ref()
            .is_some_and(|(e, p)| e == id && *p == panel);
        if !editing {
            return body;
        }
        let sending = self.sending;
        let save = Button::new("save-edit")
            .primary()
            .small()
            .label(if sending { "Saving..." } else { "Save" })
            .disabled(sending)
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                let result = this.save_edit(window, cx);
                this.report(result, cx);
            }));
        let cancel = Button::new("cancel-edit")
            .ghost()
            .small()
            .label("Cancel")
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                let result = this.edit_comment(None, panel, window, cx);
                this.report(result, cx);
            }));
        v_flex()
            .gap_2()
            .child(Textarea::new(&self.pr.edit))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(save)
                    .child(cancel)
                    .child(crate::chrome::send_hint(cx)),
            )
            .into_any_element()
    }

    /// Comment `id`'s reactions, each a button adding the user's or taking it away, with
    /// buttons to react and, as GitHub allows, to edit and delete it.
    pub(super) fn comment_footer(
        &self,
        id: &str,
        can_edit: bool,
        can_delete: bool,
        reactions: &[Reaction],
        panel: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let name = |what: &str| ElementId::Name(format!("{what}-{id}").into());
        let react = |content: &str| {
            let (id, content) = (id.to_owned(), content.to_owned());
            move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                cx.stop_propagation();
                let result = this.toggle_reaction(&id, &content, cx);
                this.report(result, cx);
            }
        };
        let chips: Vec<_> = reactions
            .iter()
            .map(|r| {
                Button::new(name(&format!("reaction-{}", r.content)))
                    .ghost()
                    .xsmall()
                    .selected(r.viewer)
                    .label(format!("{} {}", reaction_emoji(&r.content), r.count))
                    .tooltip(r.content.replace('_', " "))
                    .on_click(cx.listener(react(&r.content)))
            })
            .collect();
        let owned = id.to_owned();
        let more = Button::new(name("react"))
            .ghost()
            .xsmall()
            .icon(Icon::empty().path(crate::assets::SMILE_PLUS))
            .tooltip("Add a reaction")
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_reactions(&owned, cx);
            }));
        let editing = self.pr.editing.as_ref().is_some_and(|(e, _)| e == id);
        let owned = id.to_owned();
        let edit = (can_edit && !editing).then(|| {
            Button::new(name("edit"))
                .ghost()
                .xsmall()
                .icon(IconName::Pencil)
                .label("Edit")
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    let result = this.edit_comment(Some(&owned), panel, window, cx);
                    this.report(result, cx);
                }))
        });
        let confirming = self.pr.deleting.as_deref() == Some(id);
        let owned = id.to_owned();
        let delete = can_delete.then(|| {
            let button = Button::new(name("delete"))
                .ghost()
                .xsmall()
                .label(if confirming { "Delete it" } else { "Delete" })
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if this.pr.deleting.as_deref() == Some(owned.as_str()) {
                        let result = this.delete_comment(&owned, cx);
                        this.report(result, cx);
                    } else {
                        this.ask_delete(Some(&owned), cx);
                    }
                }));
            if confirming { button.danger() } else { button }
        });
        let keep = confirming.then(|| {
            Button::new(name("keep"))
                .ghost()
                .xsmall()
                .label("Keep it")
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.ask_delete(None, cx);
                }))
        });
        let picking = self.pr.reacting.as_deref() == Some(id);
        let picker = picking.then(|| {
            h_flex()
                .flex_wrap()
                .gap_1()
                .children(REACTIONS.iter().map(|(content, emoji)| {
                    Button::new(name(&format!("pick-{content}")))
                        .ghost()
                        .xsmall()
                        .label(*emoji)
                        .tooltip(content.replace('_', " "))
                        .on_click(cx.listener(react(content)))
                }))
        });
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .items_center()
                    .children(chips)
                    .child(more)
                    .children(edit)
                    .children(delete)
                    .children(keep),
            )
            .children(picker)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reaction(content: &str, count: u64, viewer: bool) -> Reaction {
        Reaction {
            content: content.into(),
            count,
            viewer,
        }
    }

    #[test]
    fn reactions_flip_in_order_and_go_at_zero() {
        let mut reactions = vec![reaction("heart", 1, false)];
        flip(&mut reactions, "thumbs_up", true);
        assert_eq!(
            reactions,
            [reaction("thumbs_up", 1, true), reaction("heart", 1, false)]
        );
        flip(&mut reactions, "heart", true);
        assert_eq!(reactions[1], reaction("heart", 2, true));
        flip(&mut reactions, "heart", true);
        assert_eq!(reactions[1], reaction("heart", 2, true), "already had it");
        flip(&mut reactions, "thumbs_up", false);
        assert_eq!(reactions, [reaction("heart", 2, true)]);
        flip(&mut reactions, "eyes", false);
        assert_eq!(reactions, [reaction("heart", 2, true)], "never had it");
    }
}
