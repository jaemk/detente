//! Messages the user sends the agent from a workspace window (AGENT-9): a note with the
//! selection, queued until the agent reads them with `get_messages`.

use detente_core::command::{Message, Selected};
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{InputEvent, Textarea, TextareaState};
use gpui::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui::{AnyElement, Context, Entity, Window, div, prelude::*};

use crate::workspace::Workspace;

/// A message being written: the selection when it was started, and the note box.
pub struct Composing {
    pub selection: Option<Selected>,
    pub note: Entity<TextareaState>,
}

impl Workspace {
    /// Starts a message to the agent with the focused view's selection, focusing its note box.
    pub fn compose_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selection = self.selection(None, cx).ok();
        let note = match self.composing.take() {
            Some(composing) => composing.note,
            None => {
                let note = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .auto_grow(2, 8)
                        .placeholder("Note for the agent")
                });
                cx.observe(&note, |_, _, cx| cx.notify()).detach();
                // The box takes secondary-enter: it sends the message.
                cx.subscribe_in(&note, window, |this, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter {
                        secondary: true, ..
                    } = event
                        && let Err(error) = this.send_message(window, cx)
                    {
                        this.tell(error, cx);
                    }
                })
                .detach();
                note
            }
        };
        note.update(cx, |state, cx| state.focus(window, cx));
        // A new box is not drawn yet, so focus it again once it is.
        let box_ = note.downgrade();
        window.on_next_frame(move |window, cx| {
            let _ = box_.update(cx, |state, cx| state.focus(window, cx));
        });
        self.composing = Some(Composing { selection, note });
        cx.notify();
    }

    /// Queues the message being written for the agent and focuses the shown view again.
    pub fn send_message(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let composing = self
            .composing
            .as_ref()
            .ok_or("no message is being written")?;
        let note = composing.note.read(cx).value().trim().to_owned();
        if note.is_empty() && composing.selection.is_none() {
            return Err("write a note, or select something to send".into());
        }
        let selection = composing.selection.clone();
        self.messages.push(Message { note, selection });
        self.cancel_message(window, cx);
        Ok(())
    }

    /// Drops the message being written and focuses the shown view again.
    pub fn cancel_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composing = None;
        if let Some(view) = self.active_view().cloned() {
            window.focus(&view.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// The messages queued for the agent, oldest first, leaving none. Comments written for it
    /// in diffs stop showing under their lines.
    pub fn take_messages(&mut self, cx: &mut Context<Self>) -> Vec<Message> {
        let diffs: Vec<_> = self.tabs().filter_map(|t| t.view.diff().cloned()).collect();
        for diff in diffs {
            diff.update(cx, |diff, cx| diff.agent_read(cx));
        }
        cx.notify();
        std::mem::take(&mut self.messages)
    }

    /// The panel for writing a message to the agent: shown while one is written, while some
    /// wait to be read, and in an agent session's window.
    pub(crate) fn message_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.composing.is_none() && self.messages.is_empty() && self.session.is_none() {
            return None;
        }
        let muted = cx.theme().muted_foreground;
        let waiting = match self.messages.len() {
            0 => None,
            1 => Some("1 message waiting for the agent".to_string()),
            n => Some(format!("{n} messages waiting for the agent")),
        };
        let header = h_flex()
            .justify_between()
            .text_sm()
            .text_color(muted)
            .child("Message the agent")
            .when(self.composing.is_none(), |d| {
                d.child(
                    Button::new("compose-message")
                        .ghost()
                        .xsmall()
                        .label("Send selection")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.compose_message(window, cx)),
                        ),
                )
            });
        let composing = self.composing.as_ref().map(|composing| {
            let about = composing.selection.as_ref().map_or_else(
                || "Nothing selected".to_string(),
                |s| {
                    let lines = if s.lines.start == s.lines.end {
                        s.lines.start.to_string()
                    } else {
                        format!("{}-{}", s.lines.start, s.lines.end)
                    };
                    format!("{}:{lines}", s.view.path.display())
                },
            );
            v_flex()
                .gap_2()
                .child(div().text_xs().text_color(muted).child(about))
                .child(Textarea::new(&composing.note))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("send-message")
                                .primary()
                                .label("Send")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if let Err(error) = this.send_message(window, cx) {
                                        this.tell(error, cx);
                                    }
                                })),
                        )
                        .child(
                            Button::new("cancel-message")
                                .ghost()
                                .label("Cancel")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_message(window, cx)
                                })),
                        )
                        .child(crate::chrome::send_hint(cx)),
                )
        });
        Some(
            v_flex()
                .id("messages")
                .flex_none()
                .gap_2()
                .p_3()
                .child(header)
                .children(composing)
                .children(waiting.map(|w| div().text_xs().text_color(muted).child(w)))
                .into_any_element(),
        )
    }
}
