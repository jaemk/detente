//! Patches an agent proposes (AGENT-7): each shown as a diff of the work tree before and after
//! it, with a side panel to accept (applying it with `git apply`) or reject it.

use detente_core::command::{Message, Outcome, ProposalStatus};
use detente_core::git::Repo;
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Textarea, TextareaState};
use gpui::component::{ActiveTheme, Disableable, Sizable, h_flex, v_flex};
use gpui::{AnyElement, Context, Entity, Window, div, prelude::*};

use crate::workspace::Workspace;

/// A patch proposed in a window.
pub struct Proposing {
    /// Unique within the window.
    pub id: u64,
    pub repo: Repo,
    pub patch: String,
    pub title: Option<String>,
    /// The diff view showing it, closed once it is decided.
    pub view: u64,
    /// How many files it changes.
    pub files: usize,
    pub status: ProposalStatus,
    /// Why accepting it last failed, or the last edit was refused.
    pub error: Option<String>,
    /// Whether the user changed the patch.
    pub edited: bool,
    /// The box editing the patch, while it is open.
    pub editor: Option<Entity<TextareaState>>,
    /// Whether Cancel is asking before it drops the box's edits.
    pub cancelling: bool,
}

impl Proposing {
    /// Whether the box editing the patch holds a change not saved.
    pub(crate) fn has_unsaved_edit(&self, cx: &gpui::App) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|e| e.read(cx).value().as_str() != self.patch)
    }
}

/// The patch accepted last, which can be taken back (AGENT-7).
pub struct Taken {
    /// Its proposal's id.
    pub id: u64,
    pub repo: Repo,
    /// What was applied, with the user's edits.
    pub patch: String,
    pub title: Option<String>,
    /// Whether it is being taken back.
    pub undoing: bool,
}

/// Whether the box editing a patch has the focus.
fn typing(editor: &Entity<TextareaState>, window: &Window, cx: &gpui::App) -> bool {
    use gpui::Focusable;
    editor.focus_handle(cx).is_focused(window)
}

impl Workspace {
    /// Shows `patch` against `repo`'s work tree as a diff in the focused pane. Returns the
    /// proposal's id and the diff view's.
    pub fn propose(
        &mut self,
        repo: Repo,
        patch: String,
        title: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(u64, u64), String> {
        if patch.trim().is_empty() {
            return Err("the patch is empty".into());
        }
        let (base, proposed) = repo.patch_trees(&patch).map_err(|e| e.to_string())?;
        if base == proposed {
            return Err("the patch changes nothing".into());
        }
        let files = repo.patch_paths(&patch).map_err(|e| e.to_string())?.len();
        let view = self.proposal_diff(&repo, title.as_deref(), (base, proposed), window, cx)?;
        let id = self.next_proposal;
        self.next_proposal += 1;
        self.proposals.push(Proposing {
            id,
            repo,
            patch,
            title,
            view,
            files,
            status: ProposalStatus::Pending,
            error: None,
            edited: false,
            editor: None,
            cancelling: false,
        });
        cx.notify();
        Ok((id, view))
    }

    /// Opens the diff of a proposed patch's trees in the focused pane; returns its view.
    fn proposal_diff(
        &mut self,
        repo: &Repo,
        title: Option<&str>,
        (base, proposed): (String, String),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let view = self.open_diff(repo.clone(), None, base, Some(proposed), None, window, cx)?;
        if let Some(diff) = self.diff(view) {
            let label = title.map_or("proposed patch".to_string(), |t| format!("proposed: {t}"));
            diff.update(cx, |diff, cx| {
                diff.label = Some(label);
                cx.notify();
            });
        }
        Ok(view)
    }

    /// Focuses proposal `id`'s diff, opening it again if its tab was closed.
    pub fn show_proposal(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let p = self.proposing(id)?;
        let (repo, patch, title, view) = (p.repo.clone(), p.patch.clone(), p.title.clone(), p.view);
        if self.tabs().any(|t| t.id == view) {
            return self.focus_view(Some(view), None, window, cx);
        }
        let shown = repo
            .patch_trees(&patch)
            .map_err(|e| e.to_string())
            .and_then(|trees| self.proposal_diff(&repo, title.as_deref(), trees, window, cx));
        let p = self.proposing(id)?;
        match shown {
            Ok(view) => p.view = view,
            Err(ref error) => p.error = Some(error.clone()),
        }
        cx.notify();
        shown.map(drop)
    }

    fn proposing(&mut self, id: u64) -> Result<&mut Proposing, String> {
        self.proposals
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or(format!("no proposal {id}"))
    }

    /// Where proposal `id` stands.
    pub fn proposal(&self, id: u64) -> Result<Outcome, String> {
        let p = self
            .proposals
            .iter()
            .find(|p| p.id == id)
            .ok_or(format!("no proposal {id}"))?;
        Ok(Outcome::Proposal {
            proposal: id,
            status: p.status,
            error: p.error.clone(),
            edited: p.edited.then(|| p.patch.clone()),
        })
    }

    /// Opens the box editing pending proposal `id`'s patch, or closes it unsaved when not `open`.
    pub fn edit_proposal(
        &mut self,
        id: u64,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let p = self.proposing(id)?;
        if p.status != ProposalStatus::Pending {
            return Err(format!("proposal {id} is decided"));
        }
        let typing = p.editor.take().is_some_and(|e| typing(&e, window, cx));
        p.cancelling = false;
        p.editor = open.then(|| {
            let patch = p.patch.clone();
            let editor = cx.new(|cx| TextareaState::new(window, cx).rows(16));
            editor.update(cx, |state, cx| {
                state.set_value(patch, window, cx);
                state.focus(window, cx);
            });
            editor
        });
        if typing && !open {
            self.focus_shown(window, cx);
        }
        cx.notify();
        Ok(())
    }

    /// Replaces pending proposal `id`'s patch with `patch`, checked as when proposed, and shows
    /// it in the proposal's diff view; the box editing it closes.
    pub fn save_proposal(
        &mut self,
        id: u64,
        patch: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let p = self.proposing(id)?;
        if p.status != ProposalStatus::Pending {
            return Err(format!("proposal {id} is decided"));
        }
        let checked = (|| {
            if patch.trim().is_empty() {
                return Err("the patch is empty".to_string());
            }
            let (base, proposed) = p.repo.patch_trees(&patch).map_err(|e| e.to_string())?;
            if base == proposed {
                return Err("the patch changes nothing".into());
            }
            let files = p.repo.patch_paths(&patch).map_err(|e| e.to_string())?.len();
            Ok((base, proposed, files))
        })();
        let (base, proposed, files) = match checked {
            Ok(checked) => checked,
            Err(error) => {
                p.error = Some(error.clone());
                cx.notify();
                return Err(error);
            }
        };
        if patch != p.patch {
            p.patch = patch;
            p.edited = true;
        }
        p.files = files;
        p.error = None;
        p.cancelling = false;
        let typing = p.editor.take().is_some_and(|e| typing(&e, window, cx));
        let view = p.view;
        if typing {
            self.focus_shown(window, cx);
        }
        if let Some(diff) = self.diff(view) {
            diff.update(cx, |diff, cx| {
                diff.base = base;
                diff.rev = Some(proposed);
                diff.reload(window, cx)
            })?;
        }
        cx.notify();
        Ok(())
    }

    /// Decides pending proposal `id`: `Accepted` applies it to the work tree first, and stays
    /// pending with the error when that fails. Its diff view closes once it is decided.
    pub fn decide(
        &mut self,
        id: u64,
        status: ProposalStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Outcome, String> {
        let p = self.proposing(id)?;
        if p.status != ProposalStatus::Pending {
            return self.proposal(id);
        }
        if status == ProposalStatus::Accepted
            && let Err(error) = p.repo.apply_patch(&p.patch)
        {
            p.error = Some(error.to_string());
            cx.notify();
            return self.proposal(id);
        }
        p.status = status;
        p.error = None;
        if status == ProposalStatus::Accepted {
            self.taken = Some(Taken {
                id,
                repo: p.repo.clone(),
                patch: p.patch.clone(),
                title: p.title.clone(),
                undoing: false,
            });
        }
        let p = self.proposing(id)?;
        let typing = p.editor.take().is_some_and(|e| typing(&e, window, cx));
        let view = p.view;
        if self.tabs().any(|t| t.id == view)
            && let Err(error) = self.close(view, window, cx)
        {
            log::warn!("{error}");
        }
        if typing {
            // The box the user was typing in went: the focus moves on, held or not.
            let holding = std::mem::take(&mut self.holding);
            self.refocused |= holding;
            self.focus_shown(window, cx);
            self.holding = holding;
        }
        cx.notify();
        self.proposal(id)
    }

    /// Takes the patch accepted last back out of the work tree, off the UI thread, and tells
    /// the agent with a message. When it no longer applies in reverse, nothing changes and the
    /// window says why.
    pub fn undo_patch(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let taken = self.taken.as_mut().ok_or("no patch was accepted")?;
        if taken.undoing {
            return Err("the patch is being taken back".into());
        }
        taken.undoing = true;
        let (id, repo, patch) = (taken.id, taken.repo.clone(), taken.patch.clone());
        let title = taken.title.clone();
        let reverted = cx.background_spawn(async move { repo.revert_patch(&patch) });
        cx.spawn(async move |this, cx| {
            let result = reverted.await;
            let _ = this.update(cx, |this, cx| {
                // Another patch may have been accepted meanwhile.
                let shown = this.taken.as_ref().is_some_and(|t| t.id == id);
                match result {
                    Ok(()) => {
                        if shown {
                            this.taken = None;
                        }
                        let title = title.map_or_else(String::new, |t| format!(" ({t})"));
                        this.messages.push(Message {
                            note: format!(
                                "The user took back patch {id}{title}; its changes were removed \
                                 from the work tree."
                            ),
                            selection: None,
                        });
                    }
                    Err(error) => {
                        if let Some(taken) = this.taken.as_mut().filter(|_| shown) {
                            taken.undoing = false;
                        }
                        this.tell(format!("could not take the patch back: {error}"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        Ok(())
    }

    /// The line saying which patch was accepted last, with buttons to take it back and to
    /// drop the line.
    fn taken_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let taken = self.taken.as_ref()?;
        let muted = cx.theme().muted_foreground;
        let what = taken.title.clone().unwrap_or_else(|| "patch".into());
        let undo = Button::new("undo-patch")
            .ghost()
            .xsmall()
            .label("Undo")
            .disabled(taken.undoing)
            .tooltip("Take its changes out of the work tree")
            .debug_selector(|| "undo-patch".into())
            .on_click(cx.listener(|this, _, _, cx| {
                if let Err(error) = this.undo_patch(cx) {
                    this.tell(error, cx);
                }
            }));
        let dismiss = Button::new("dismiss-patch")
            .ghost()
            .xsmall()
            .icon(IconName::X)
            .tooltip("Dismiss")
            .debug_selector(|| "dismiss-patch".into())
            .on_click(cx.listener(|this, _, _, cx| {
                this.taken = None;
                cx.notify();
            }));
        Some(
            h_flex()
                .gap_2()
                .px_3()
                .py_2()
                .text_sm()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(muted)
                        .child(format!("Accepted {what}")),
                )
                .child(undo)
                .child(dismiss)
                .into_any_element(),
        )
    }

    /// The patch section of the side panel: the patch accepted last, and the oldest pending
    /// proposal.
    pub(crate) fn proposal_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let taken = self.taken_line(cx);
        let pending = self.pending_panel(cx);
        if taken.is_none() {
            return pending;
        }
        Some(
            v_flex()
                .flex_none()
                .children(taken)
                .children(pending)
                .into_any_element(),
        )
    }

    /// The panel of the oldest pending proposal, if there is one.
    fn pending_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self
            .proposals
            .iter()
            .find(|p| p.status == ProposalStatus::Pending)?;
        let id = p.id;
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let pending = self
            .proposals
            .iter()
            .filter(|p| p.status == ProposalStatus::Pending)
            .count();
        let files = match p.files {
            1 => "1 file".to_string(),
            n => format!("{n} files"),
        };
        let accept = cx.listener(move |this, _, window, cx| {
            if let Err(error) = this.decide(id, ProposalStatus::Accepted, window, cx) {
                this.tell(error, cx);
            }
        });
        let reject = cx.listener(move |this, _, window, cx| {
            if let Err(error) = this.decide(id, ProposalStatus::Rejected, window, cx) {
                this.tell(error, cx);
            }
        });
        let edited = p.edited;
        if let Some(editor) = p.editor.clone() {
            let save = cx.listener(move |this, _, window, cx| {
                let patch = this
                    .proposals
                    .iter()
                    .find(|p| p.id == id)
                    .and_then(|p| p.editor.as_ref())
                    .map(|e| e.read(cx).value().to_string());
                if let Some(patch) = patch
                    && let Err(error) = this.save_proposal(id, patch, window, cx)
                {
                    this.tell(error, cx);
                }
            });
            // Dropping an edited box asks first.
            let cancel = cx.listener(move |this, _, window, cx| {
                if let Some(p) = this.proposals.iter_mut().find(|p| p.id == id)
                    && !p.cancelling
                    && p.has_unsaved_edit(cx)
                {
                    p.cancelling = true;
                    cx.notify();
                    return;
                }
                if let Err(error) = this.edit_proposal(id, false, window, cx) {
                    this.tell(error, cx);
                }
            });
            let keep = cx.listener(move |this, _, _, cx| {
                if let Some(p) = this.proposals.iter_mut().find(|p| p.id == id) {
                    p.cancelling = false;
                    cx.notify();
                }
            });
            return Some(
                v_flex()
                    .id("proposal")
                    .flex_none()
                    .gap_2()
                    .p_3()
                    .child(div().text_sm().text_color(muted).child("Edit the patch"))
                    .child(Textarea::new(&editor).font_family("monospace").text_xs())
                    .children(
                        p.error
                            .clone()
                            .map(|e| div().text_xs().text_color(danger).child(e)),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("save-patch")
                                    .primary()
                                    .label("Save")
                                    .on_click(save),
                            )
                            .map(|row| {
                                if !p.cancelling {
                                    return row.child(
                                        Button::new("cancel-patch-edit")
                                            .ghost()
                                            .label("Cancel")
                                            .debug_selector(|| "cancel-patch-edit".into())
                                            .on_click(cancel),
                                    );
                                }
                                row.child(
                                    Button::new("confirm-cancel-patch-edit")
                                        .danger()
                                        .label("Confirm: drop edits")
                                        .debug_selector(|| "confirm-cancel-patch-edit".into())
                                        .on_click(cancel),
                                )
                                .child(
                                    Button::new("keep-patch-edit")
                                        .ghost()
                                        .label("Not yet")
                                        .on_click(keep),
                                )
                            }),
                    )
                    .into_any_element(),
            );
        }
        let edit = cx.listener(move |this, _, window, cx| {
            if let Err(error) = this.edit_proposal(id, true, window, cx) {
                this.tell(error, cx);
            }
        });
        Some(
            v_flex()
                .id("proposal")
                .flex_none()
                .gap_2()
                .p_3()
                .child(
                    h_flex()
                        .justify_between()
                        .text_sm()
                        .text_color(muted)
                        .child("Proposed patch")
                        .when(pending > 1, |d| d.child(format!("1 of {pending}"))),
                )
                .children(p.title.clone().map(|t| div().child(t)))
                .child(div().text_xs().text_color(muted).child(if edited {
                    format!("{files}, edited")
                } else {
                    files
                }))
                .children(
                    p.error
                        .clone()
                        .map(|e| div().text_xs().text_color(danger).child(e)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("accept-patch")
                                .primary()
                                .label("Accept")
                                .on_click(accept),
                        )
                        .child(
                            Button::new("reject-patch")
                                .ghost()
                                .label("Reject")
                                .on_click(reject),
                        )
                        .child(
                            Button::new("edit-patch")
                                .ghost()
                                .label("Edit")
                                .on_click(edit),
                        )
                        .child(Button::new("show-patch").ghost().label("Show").on_click(
                            cx.listener(move |this, _, window, cx| {
                                if let Err(error) = this.show_proposal(id, window, cx) {
                                    this.tell(error, cx);
                                }
                            }),
                        )),
                )
                .into_any_element(),
        )
    }
}
