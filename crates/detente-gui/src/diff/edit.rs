//! A pull request's title, description, and base changed on GitHub (REVIEW-1).

use detente_core::github::{Described, Task};
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{Disableable, Sizable};
use gpui::{App, Context, InteractiveElement, SharedString, Window};

use super::{ChooseBase, DiffView};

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
        self.refocus(window, cx);
        cx.notify();
    }

    /// The title and description as their boxes hold them, trimmed.
    fn pull_written(&self, cx: &App) -> (String, String) {
        let title = self.pr.pull_title.read(cx).value();
        let body = self.pr.pull_description.read(cx).value();
        (title.trim().to_owned(), body.trim().to_owned())
    }

    /// Whether the title or description was edited and not saved.
    pub(super) fn unsaved_pull_edit(&self, cx: &App) -> bool {
        let Some(pull) = self.pull.as_ref().filter(|_| self.pr.editing_pull) else {
            return false;
        };
        self.pull_written(cx) != (pull.title.trim().to_owned(), pull.body.trim().to_owned())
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

    /// Sends the title and description boxes' text, as the user. Once GitHub has it, the pull
    /// request shows it and, unless more was typed meanwhile, the boxes close; when GitHub
    /// refuses, they keep the text and the error is shown.
    pub fn save_pull_edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        if !self.pr.editing_pull {
            return Err("the pull request is not being edited".into());
        }
        if self.pr.acting {
            return Err("a change to the pull request is being sent".into());
        }
        let (title, body) = self.pull_written(cx);
        if title.is_empty() {
            return Err("the title is empty".into());
        }
        // Only what was changed, so an edit made on GitHub to the other is not undone.
        let new_title = Some(title.clone()).filter(|title| title != pull.title.trim());
        let new_body = Some(body.clone()).filter(|body| body != pull.body.trim());
        if new_title.is_none() && new_body.is_none() {
            self.cancel_pull_edit(window, cx);
            return Ok(());
        }
        let id = pull.id.clone();
        self.pr.acting = true;
        self.pr.sync_error = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let (sent_title, sent_body) = (new_title.clone(), new_body.clone());
        let sent = crate::busy::spawn("Saving to GitHub...", cx, async move {
            let (title, body) = (sent_title.as_deref(), sent_body.as_deref());
            connect.client()?.update_pull(&id, title, body, None)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                this.pr.acting = false;
                match result {
                    Ok(()) => {
                        let unchanged = this.pull_written(cx) == (title, body);
                        if let Some(pull) = this.pull.as_mut() {
                            pull.title = new_title.unwrap_or_else(|| pull.title.clone());
                            pull.body = new_body.unwrap_or_else(|| pull.body.clone());
                        }
                        window.set_window_title(&this.title());
                        if unchanged {
                            this.cancel_pull_edit(window, cx);
                        }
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
        let acting = self.pr.acting;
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
        let base = format!("{}/{}", repository.owner, repository.name);
        let head = pull.head_repository.as_ref();
        let own = head.is_some_and(|head| head.eq_ignore_ascii_case(&base));
        let head = own.then(|| pull.head_ref.clone());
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
        if self.pr.acting {
            return Err("a change to the pull request is being sent".into());
        }
        if !pull.can_edit || pull.state != detente_core::github::PullState::Open {
            return Err("the base cannot be changed".into());
        }
        let id = pull.id.clone();
        self.pr.acting = true;
        self.pr.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let sent_base = base.clone();
        let sent = crate::busy::spawn("Changing the base...", cx, async move {
            connect
                .client()?
                .update_pull(&id, None, None, Some(&sent_base))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                this.pr.acting = false;
                this.pr.rebasing = None;
                match result {
                    Ok(()) => {
                        this.pr.actions_open = false;
                        let _ = this.refresh_pull(window, cx);
                        // After the refresh, which clears the notice.
                        this.say_done(format!("the pull request's base is now {base}"), cx);
                    }
                    Err(error) => {
                        this.pr.sync_error = Some(format!("could not change the base: {error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }
}
