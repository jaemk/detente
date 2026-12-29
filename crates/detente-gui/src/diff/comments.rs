//! The user's comments on a pull request edited and deleted, and reactions to its comments: those
//! of its review threads and its top-level ones (REVIEW-5).

use detente_core::github::{
    CommentKind, Edited, Event, PullState, REACTIONS, ReviewComment, Saved, Texts, TimelineItem,
    has_marks,
};
use detente_core::outbox::waiting_id;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::Input;
use gpui::component::{Disableable, Sizable, h_flex, v_flex};
use gpui::{
    AnyElement, App, Context, InteractiveElement, IntoElement, ParentElement, Styled, Window, px,
};

use super::DiffView;
use crate::QuoteInNewIssue;
use crate::comments::{self, Act, Comments, Found, Host, LedTo, Open, Said, flip};
use crate::edits::{self, MARKED};
use crate::outbox::shared;

/// What is said of a review whose dismissing got no answer.
const MAY_BE_DISMISSED: &str = "the review may have been dismissed";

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
            Act::AskHide(id) => {
                self.toggle_hide_reasons(&id, cx);
                Ok(())
            }
            Act::Hide(id, reason) => self.hide_comment(&id, reason, cx),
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
    pub(super) fn find_comment(&mut self, id: &str) -> Option<Found<'_>> {
        let pull = self.pull.as_mut()?;
        for thread in &mut pull.threads {
            if let Some(c) = thread.comments.iter_mut().find(|c| c.id == id) {
                return Some(Found {
                    kind: CommentKind::Review,
                    can_edit: c.can_edit,
                    can_delete: c.can_delete,
                    hiding: Some(&mut c.hiding),
                    body: &mut c.body,
                    reactions: &mut c.reactions,
                });
            }
        }
        comments::find(&mut pull.timeline, id)
    }

    /// Opens the box editing comment `id`, holding its text: in the conversation panel when
    /// `panel`, else under its thread's lines. `None` closes it. Refused while it holds another
    /// comment's text, changed and not saved; for the comment it is open on, it gets the keys.
    pub fn edit_comment(
        &mut self,
        id: Option<&str>,
        panel: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(id) = id else {
            self.pr.editing = None;
            self.hold_edited(cx);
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
        if let Some((open, _)) = self.pr.editing.clone().filter(|_| self.unsaved_edit(cx)) {
            if open == id {
                self.pr.editing = Some((open, panel));
                self.pr.edit.update(cx, |state, cx| state.focus(window, cx));
                self.lay_out();
                cx.notify();
                return Ok(());
            }
            if self.find_comment(&open).is_some() {
                return Err(super::OTHER_EDIT.into());
            }
        }
        self.pr.editing = Some((id.to_owned(), panel));
        self.pr.edit_from.clone_from(&body);
        self.hold_edited(cx);
        self.pr.edit.update(cx, |state, cx| {
            state.set_value(body, window, cx);
            state.focus(window, cx);
        });
        self.lay_out();
        cx.notify();
        Ok(())
    }

    /// Whether a comment is being edited and its box does not hold the comment's text, as it is
    /// or as the box opened with it.
    pub(super) fn unsaved_edit(&self, cx: &App) -> bool {
        let (Some((id, _)), Some(pull)) = (&self.pr.editing, &self.pull) else {
            return false;
        };
        let reviews = pull.threads.iter().flat_map(|t| &t.comments);
        let mut bodies = reviews
            .map(|c| (&c.id, &c.body))
            .chain(pull.timeline.iter().filter_map(|item| match &item.event {
                Event::Comment { id, body, .. } | Event::Review { id, body, .. } => {
                    Some((id, body))
                }
                _ => None,
            }));
        let (text, from) = (self.edit_text(cx), &self.pr.edit_from);
        let now = bodies
            .find(|(c, _)| *c == id)
            .map_or(from, |(_, body)| body);
        edits::changed(&text, from, now)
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
    /// box keeps the text and the error is shown. A comment that was changed there too is not
    /// written over: that goes in the box, to be saved again.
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
        if has_marks(&body) {
            return Err(MARKED.into());
        }
        let kind = self
            .find_comment(&id)
            .ok_or_else(|| format!("no comment {id}"))?
            .kind;
        if let (Some(waiting), Some(outbox)) = (waiting_id(&id), shared(cx)) {
            outbox.update(cx, |outbox, cx| outbox.edit(waiting, &body, cx))?;
            return self.edit_comment(None, false, window, cx);
        }
        if !self.unsaved_edit(cx) {
            return self.edit_comment(None, false, window, cx);
        }
        self.sending = true;
        self.pr.sync_error = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let from = Texts::new("", &self.pr.edit_from);
        let (sent_id, sent_from, written) = (id.clone(), from.clone(), Texts::new("", &body));
        let sent = crate::busy::spawn("Saving comment...", cx, async move {
            (connect.client()?).save_texts(Edited::Comment(kind), &sent_id, &sent_from, &written)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                this.sending = false;
                match result {
                    Ok(saved) => {
                        let open = this.pr.editing.as_ref().is_some_and(|(e, _)| *e == id);
                        let now = match saved {
                            Saved::Done => {
                                if open && this.edit_text(cx).trim() == body {
                                    this.pr.editing = None;
                                    this.hold_edited(cx);
                                    this.refocus(window, cx);
                                }
                                body
                            }
                            Saved::Meanwhile(now) => {
                                if open {
                                    let texts = (&from, &now);
                                    let edit = &this.pr.edit;
                                    let said =
                                        edits::take_in(None, edit, texts, "comment", window, cx);
                                    this.pr.sync_error = Some(said);
                                }
                                now.body
                            }
                        };
                        if let Some(found) = this.find_comment(&id) {
                            found.body.clone_from(&now);
                        }
                        if open {
                            this.pr.edit_from = now;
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
        if let (Some(waiting), Some(outbox)) = (waiting_id(id), shared(cx)) {
            self.pr.deleting = None;
            outbox.update(cx, |outbox, cx| outbox.remove(waiting, cx))?;
            self.forget_comment(id, cx);
            self.hold_edited(cx);
            cx.notify();
            return Ok(());
        }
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
                    Ok(()) => this.forget_comment(&id, cx),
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

    /// Lists why to hide comment `id` under it, or closes the list.
    pub fn toggle_hide_reasons(&mut self, id: &str, cx: &mut Context<Self>) {
        self.pr.hiding = match self.pr.hiding.as_deref() {
            Some(open) if open == id => None,
            _ => Some(id.to_owned()),
        };
        cx.notify();
    }

    /// Hides comment `id` for everyone on GitHub for `reason` (one of `HIDE_REASONS`' names), or
    /// shows it again with `None`. Once GitHub has done it, it folds here too; when GitHub
    /// refuses, the error is shown.
    pub fn hide_comment(
        &mut self,
        id: &str,
        reason: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let found = self
            .find_comment(id)
            .ok_or_else(|| format!("no comment {id}"))?;
        if !found.hiding.is_some_and(|hiding| hiding.allowed) {
            return Err("GitHub does not let you hide that comment".into());
        }
        self.pr.hiding = None;
        self.pr.sync_error = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let (id, sent_id) = (id.to_owned(), id.to_owned());
        let sent = crate::busy::spawn("Saving to GitHub...", cx, async move {
            connect.client()?.hide_comment(&sent_id, reason)
        });
        cx.spawn(async move |this, cx| {
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        if let Some(found) = this.find_comment(&id) {
                            found.hide(reason);
                        }
                        this.lay_out();
                    }
                    Err(error) => {
                        let what = if reason.is_some() { "hide" } else { "unhide" };
                        let error = format!("could not {what} the comment: {error}");
                        this.pr.sync_error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Whether the viewer may dismiss a review of `state`: it approves or blocks the shown
    /// pull request, which is open, and they can write to its repository.
    pub(super) fn can_dismiss(&self, state: &str) -> bool {
        matches!(state, "approved" | "changes_requested")
            && (self.pull.as_ref()).is_some_and(|p| p.can_write() && p.state == PullState::Open)
    }

    /// Opens the box asking why review `id` is dismissed, or closes it with `None`.
    pub fn ask_dismiss(&mut self, id: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.pr.dismissing = id.map(str::to_owned);
        match id {
            Some(_) => self.pr.dismiss_why.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            }),
            None => self.refocus(window, cx),
        }
        cx.notify();
    }

    /// Dismisses the review the box is open on, with the reason in it, which GitHub requires.
    /// The pull request is then read again; when GitHub refuses, the box stays and the error is
    /// shown.
    pub fn dismiss_review(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let id = (self.pr.dismissing.clone()).ok_or("no review is being dismissed")?;
        let why = self.pr.dismiss_why.read(cx).value().trim().to_owned();
        if why.is_empty() {
            return Err("say why the review is dismissed".into());
        }
        if self.sending {
            return Err("still sending".into());
        }
        self.sending = true;
        self.pr.sync_error = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let review = id.clone();
        let sent = crate::busy::spawn("Dismissing the review...", cx, async move {
            connect.client()?.dismiss_review(&review, &why)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                this.sending = false;
                match result {
                    Ok(()) => {
                        if this.pr.dismissing.as_ref() == Some(&id) {
                            this.ask_dismiss(None, window, cx);
                        }
                        // At once: reading it again takes a moment, and may be held.
                        let timeline = this.pull.iter_mut().flat_map(|pull| &mut pull.timeline);
                        for item in timeline {
                            if let Event::Review { id: of, state, .. } = &mut item.event
                                && *of == id
                            {
                                *state = "dismissed".into();
                            }
                        }
                        this.read_again(window, cx);
                    }
                    Err(error) => {
                        this.say_failed("dismiss the review", MAY_BE_DISMISSED, &error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Closes the box on a review that the pull request, read again, has as dismissed: by one
    /// whose answer was lost, or someone else.
    pub(super) fn find_dismissed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(id), Some(pull)) = (&self.pr.dismissing, &self.pull) else {
            return;
        };
        let dismissed = pull.timeline.iter().any(|item| {
            matches!(&item.event, Event::Review { id: of, state, .. }
                if of == id && state == "dismissed")
        });
        if dismissed && !self.sending {
            self.pr
                .sync_error
                .take_if(|error| error.starts_with(MAY_BE_DISMISSED));
            self.ask_dismiss(None, window, cx);
        }
    }

    /// The box asking why a review is dismissed, with its buttons.
    pub(super) fn dismiss_box(&self, cx: &Context<Self>) -> AnyElement {
        let sending = self.sending;
        let send = Button::new("dismiss-review")
            .danger()
            .small()
            .label("Dismiss review")
            .loading(self.pending("dismiss-review"))
            .disabled(sending)
            .debug_selector(|| "dismiss-review".into())
            .on_click(cx.listener(|this, _, window, cx| {
                let result = this.dismiss_review(window, cx);
                this.pressed("dismiss-review", result, cx);
            }));
        let cancel = Button::new("cancel-dismiss")
            .ghost()
            .small()
            .label("Cancel")
            .debug_selector(|| "cancel-dismiss".into())
            .on_click(cx.listener(|this, _, window, cx| this.ask_dismiss(None, window, cx)));
        v_flex()
            .pl(px(26.))
            .gap_1()
            .child(Input::new(&self.pr.dismiss_why).small().disabled(sending))
            .child(h_flex().gap_1().child(send).child(cancel))
            .into_any_element()
    }

    /// Takes comment `id` out of the pull request, with a thread it leaves empty.
    fn forget_comment(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.pr.editing.as_ref().is_some_and(|(e, _)| e == id) {
            self.pr.editing = None;
            self.hold_edited(cx);
        }
        if self.pr.reacting.as_deref() == Some(id) {
            self.pr.reacting = None;
        }
        let threads = self.pull.as_ref().map_or(&[][..], |pull| &pull.threads);
        let emptied =
            (threads.iter()).position(|t| t.comments.len() == 1 && t.comments[0].id == id);
        if emptied.is_some() && emptied == self.pr.replying {
            // Given back once the pull request is read again.
            self.set_reply_aside(cx);
        }
        let Some(pull) = self.pull.as_mut() else {
            return;
        };
        pull.timeline
            .retain(|item| !matches!(&item.event, Event::Comment { id: c, .. } if c == id));
        for thread in &mut pull.threads {
            thread.comments.retain(|c| c.id != id);
        }
        if let Some(index) = emptied {
            pull.threads.remove(index);
            // The threads after it move up one.
            if let Some(replying) = self.pr.replying.filter(|replying| *replying > index) {
                self.pr.replying = Some(replying - 1);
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

    /// Closes the choices open under a comment, of a reaction or of why to hide it, and takes back
    /// the question whether to delete it. Returns whether any was.
    pub(super) fn close_choices(&mut self, cx: &mut Context<Self>) -> bool {
        let pr = &mut self.pr;
        let open = [&mut pr.reacting, &mut pr.hiding, &mut pr.deleting].map(Option::take);
        let any = open.iter().any(Option::is_some);
        if any {
            cx.notify();
        }
        any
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
        if waiting_id(id).is_some() {
            return Err(super::outbox::UNSENT.into());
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
            host: Host::Named(self.host()),
            page: self.pull.as_ref().map_or("", |pull| &pull.url),
            editing: (self.pr.editing.as_ref()).map(|(id, panel)| (id.as_str(), *panel)),
            edit: &self.pr.edit,
            saving: self.sending,
            deleting: self.pr.deleting.as_deref(),
            reacting: self.pr.reacting.as_deref(),
            hiding: self.pr.hiding.as_deref(),
        }
    }

    /// Comment `id`'s body: `body`, folded when it is `hidden` (why), or the box editing it
    /// while that is open here (in the conversation panel when `panel`).
    pub(super) fn comment_body(
        &self,
        id: &str,
        panel: bool,
        body: AnyElement,
        hidden: Option<&str>,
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
        comments::body(&self.open_comments(), id, panel, body, hidden, suggest, cx)
    }

    /// Whether the comment being edited is a thread's that a suggestion could be added to.
    fn takes_suggestion_in_edit(&self) -> bool {
        self.edited_thread()
            .is_some_and(|index| self.lines_to_suggest_on(index).is_ok())
    }

    /// What the right-click menu of review comment `comment` acts on. One not sent yet has none,
    /// nor has one being edited, whose box has its own.
    pub(super) fn review_comment_menu(&self, comment: &ReviewComment) -> Option<QuoteInNewIssue> {
        let editing = self
            .pr
            .editing
            .as_ref()
            .is_some_and(|(e, _)| *e == comment.id);
        (!editing && !comment.url.is_empty()).then(|| QuoteInNewIssue {
            root: self.repo.root().to_path_buf(),
            repository: self.pull.as_ref().map(|pull| pull.repository.clone()),
            author: comment.author.clone(),
            url: comment.url.clone(),
            body: comment.body.clone(),
        })
    }

    /// [`Self::review_comment_menu`] of the review or comment `item` of the timeline.
    pub(super) fn timeline_menu(&self, item: &TimelineItem) -> Option<QuoteInNewIssue> {
        let ((id, _), editing) = (item.said()?, self.pr.editing.as_ref());
        let repository = self.pull.as_ref().map(|pull| &pull.repository);
        let quoted = comments::quoted(self.repo.root(), repository, item)?;
        (!editing.is_some_and(|(e, _)| e == id)).then_some(quoted)
    }

    /// The comment the keys are at: the first of the thread at the cursor, else the one a link
    /// led to.
    fn comment_at_keys(&self) -> Result<QuoteInNewIssue, String> {
        let pull = self.pull.as_ref().ok_or("no pull request is shown")?;
        let at = (self.thread_at_cursor().ok())
            .and_then(|index| pull.threads[index].comments.first())
            .and_then(|comment| self.review_comment_menu(comment));
        let led_to = || {
            let led_to = self.pr.led_to.as_ref();
            (pull.timeline.iter())
                .find(|item| LedTo::is(led_to, item))
                .and_then(|item| self.timeline_menu(item))
        };
        at.or_else(led_to)
            .ok_or("no comment at the cursor: go to one first, or right-click it".into())
    }

    /// Copies the web address of the comment the keys are at.
    pub(super) fn copy_comment_link(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let comment = self.comment_at_keys()?;
        self.notice = Some(comments::copy_link(&comment, cx));
        cx.notify();
        Ok(())
    }

    /// Asks the window for an issue that quotes the comment the keys are at.
    pub(super) fn new_issue_from_comment(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let comment = self.comment_at_keys()?;
        window.dispatch_action(Box::new(comment), cx);
        Ok(())
    }

    /// Comment `said`'s reactions and the buttons to react, edit, hide, and delete it, then
    /// those of `extra`.
    pub(super) fn comment_footer(
        &self,
        said: &Said,
        panel: bool,
        extra: impl IntoIterator<Item = Button>,
        cx: &Context<Self>,
    ) -> AnyElement {
        comments::footer(&self.open_comments(), said, panel, extra, cx)
    }
}
