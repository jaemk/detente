//! A pull request's title, description, and base changed on GitHub (REVIEW-1).

use detente_core::github::{Described, Edited, Saved, Task, Texts, has_marks, same_text};
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{Disableable, Sizable};
use gpui::{App, Context, InteractiveElement, SharedString, Window};

use super::{ChooseBase, DiffView};
use crate::edits::{self, MARKED};

/// Ask to open the pull request into branch `name` instead: the base list's choice.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct SetPullBase {
    pub name: String,
}

impl DiffView {
    /// Opens the boxes holding the pull request's title and description, the latter in the
    /// conversation.
    pub fn edit_pull(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        if !pull.can_edit {
            return Err("GitHub does not let you edit this pull request".into());
        }
        let (title, body) = (pull.title.clone(), pull.body.clone());
        // Opening it again keeps what is written.
        if !self.pr.editing_pull {
            self.pr.editing_pull = true;
            self.pr.pull_from = Texts::new(&title, &body);
            (self.pr.pull_title).update(cx, |state, cx| state.set_value(title, window, cx));
            (self.pr.pull_description).update(cx, |state, cx| state.set_value(body, window, cx));
        }
        self.show_conversation(true, window, cx);
        (self.pr.pull_title).update(cx, |state, cx| state.focus(window, cx));
        Ok(())
    }

    /// Closes the title and description boxes, dropping what was written.
    pub fn cancel_pull_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pr.editing_pull = false;
        self.keep_unsent(cx);
        self.refocus(window, cx);
        cx.notify();
    }

    /// The title and description as their boxes hold them, trimmed.
    pub(super) fn pull_written(&self, cx: &App) -> Texts {
        let title = self.pr.pull_title.read(cx).value();
        let body = self.pr.pull_description.read(cx).value();
        Texts::new(title.trim(), body.trim())
    }

    /// Whether the title or description was edited and not saved.
    pub(super) fn unsaved_pull_edit(&self, cx: &App) -> bool {
        let Some(pull) = self.pull.as_ref().filter(|_| self.pr.editing_pull) else {
            return false;
        };
        let (written, from) = (self.pull_written(cx), &self.pr.pull_from);
        edits::changed(&written.title, &from.title, &pull.title)
            || edits::changed(&written.body, &from.body, &pull.body)
    }

    /// Ticks the `nth` task of the description ([`Task`]), or takes its tick off. It shows at
    /// once, and is put back with an error when GitHub refuses.
    pub fn tick_task(&mut self, nth: usize, ticked: bool, cx: &mut Context<Self>) {
        let Some(pull) = self.pull.as_mut().filter(|pull| pull.can_edit) else {
            return;
        };
        let task = Task::new(&pull.body, nth);
        let Some((task, body)) = task.and_then(|t| Some((t.clone(), t.tick(&pull.body, ticked)?)))
        else {
            return;
        };
        pull.body = body;
        let id = pull.id.clone();
        self.pr.sync_error = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let undone = task.clone();
        let sent = crate::busy::spawn("Saving to GitHub...", cx, async move {
            (connect.client()?).tick(Described::Pull, &id, &task, ticked)
        });
        cx.spawn(async move |this, cx| {
            let result = sent.await;
            drop(writing);
            let Err(error) = result else { return };
            let _ = this.update(cx, |this, cx| {
                if let Some(pull) = this.pull.as_mut()
                    && let Some(body) = undone.tick(&pull.body, !ticked)
                {
                    pull.body = body;
                }
                this.pr.sync_error = Some(format!("could not change the task: {error}"));
                cx.notify();
            });
        })
        .detach();
    }

    /// Sends what was changed in the title and description boxes, as the user. Once GitHub has
    /// it, the pull request shows it and, unless more was typed meanwhile, the boxes close; when
    /// GitHub refuses, they keep the text and the error is shown. What was changed there too is
    /// not written over: it goes in the boxes, to be saved again.
    pub fn save_pull_edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        if !self.pr.editing_pull {
            return Err("the pull request is not being edited".into());
        }
        let written = self.pull_written(cx);
        if written.title.is_empty() {
            return Err("the title is empty".into());
        }
        if has_marks(&written.body) {
            return Err(MARKED.into());
        }
        if !self.unsaved_pull_edit(cx) {
            self.cancel_pull_edit(window, cx);
            return Ok(());
        }
        let (id, from) = (pull.id.clone(), self.pr.pull_from.clone());
        let saving = self.begin("Saving the title and description...", cx)?;
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let (sent_from, sent) = (from.clone(), written.clone());
        let sent = crate::busy::change(saving, cx, async move {
            (connect.client()?).save_texts(Edited::Pull, &id, &sent_from, &sent)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                this.pr.acting = None;
                match result {
                    Ok(Saved::Done) => {
                        let unchanged = this.pull_written(cx) == written;
                        if let Some(pull) = this.pull.as_mut() {
                            if !same_text(&written.title, &from.title) {
                                pull.title.clone_from(&written.title);
                            }
                            if !same_text(&written.body, &from.body) {
                                pull.body.clone_from(&written.body);
                            }
                        }
                        this.pr.pull_from = written;
                        window.set_window_title(&this.title());
                        if unchanged {
                            this.cancel_pull_edit(window, cx);
                        }
                        this.lay_out();
                    }
                    Ok(Saved::Meanwhile(now)) => {
                        let boxes = (&this.pr.pull_title, &this.pr.pull_description);
                        let said = edits::take_in(
                            Some(boxes.0),
                            boxes.1,
                            (&from, &now),
                            "description",
                            window,
                            cx,
                        );
                        this.pr.sync_error = Some(said);
                        if let Some(pull) = this.pull.as_mut() {
                            pull.title.clone_from(&now.title);
                            pull.body.clone_from(&now.body);
                        }
                        this.pr.pull_from = now;
                        window.set_window_title(&this.title());
                        this.lay_out();
                    }
                    Err(error) => {
                        this.pr.sync_error =
                            Some(format!("could not edit the pull request: {error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// The boxes' Save and Cancel buttons, told apart by `place`.
    pub(super) fn pull_edit_buttons(&self, place: &str, cx: &mut Context<Self>) -> [Button; 2] {
        let acting = self.pr.acting.is_some();
        let id = SharedString::from(format!("save-pull-{place}"));
        let save = Button::new(id.clone())
            .debug_selector({
                let name = format!("save-pull-{place}");
                move || name
            })
            .primary()
            .small()
            .label("Save")
            .loading(self.pending(id.clone()))
            .disabled(acting)
            .on_click(cx.listener(move |this, _, window, cx| {
                let result = this.save_pull_edit(window, cx);
                this.pressed(id.clone(), result, cx);
            }));
        let cancel = Button::new(format!("cancel-pull-{place}"))
            .ghost()
            .small()
            .label("Cancel")
            .on_click(cx.listener(|this, _, window, cx| this.cancel_pull_edit(window, cx)));
        [save, cancel]
    }

    /// Lists the branches the pull request can be opened into, read off the UI thread, for the
    /// window to offer.
    pub fn choose_base(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        if !pull.can_edit {
            return Err("GitHub does not let you edit this pull request".into());
        }
        let repository = pull.repository.clone();
        let head = pull.own_branch().then(|| pull.head_ref.clone());
        let repo = self.repo.clone();
        let listing = crate::busy::read("Reading the branches...", cx, async move {
            repo.remote_branches(&repository)
        });
        cx.spawn(async move |this, cx| {
            let listed = listing.await;
            let _ = this.update(cx, |this, cx| match listed {
                Ok(mut branches) => {
                    branches.retain(|name| head.as_ref() != Some(name));
                    cx.emit(ChooseBase(branches));
                }
                Err(error) => this.report(Err(error), cx),
            });
        })
        .detach();
        Ok(())
    }

    /// Asks to confirm opening the pull request into branch `name` instead (its button then
    /// does), or stops asking with `None`.
    pub fn ask_base(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        let base = self.pull.as_ref().map(|p| &p.base_ref);
        self.pr.rebasing = name.filter(|name| base != Some(name));
        if self.pr.rebasing.is_some() {
            self.pr.actions_open = true;
        }
        cx.notify();
    }

    /// Opens the pull request into the branch asked about, as the user, then reads it again.
    pub fn change_base(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        let base = self.pr.rebasing.clone().ok_or("no base was chosen")?;
        if !pull.can_edit || pull.state != detente_core::github::PullState::Open {
            return Err("the base cannot be changed".into());
        }
        let id = pull.id.clone();
        let changing = self.begin(format!("Changing the base to {base}..."), cx)?;
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let sent_base = base.clone();
        let sent = crate::busy::spawn(changing, cx, async move {
            connect
                .client()?
                .update_pull(&id, None, None, Some(&sent_base))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                this.pr.acting = None;
                this.pr.rebasing = None;
                match result {
                    Ok(()) => {
                        this.pr.actions_open = false;
                        // At once: reading it again takes a moment, and may be held.
                        if let Some(pull) = this.pull.as_mut() {
                            pull.base_ref.clone_from(&base);
                        }
                        this.pr.stack.landed = None;
                        this.read_again(window, cx);
                        // After the refresh, which clears the notice.
                        this.say_done(format!("the pull request's base is now {base}"), cx);
                    }
                    Err(error) => {
                        let may = format!("the base may have been changed to {base}");
                        this.say_failed("change the base", &may, &error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }
}
