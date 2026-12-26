//! Messages the user sends the agent from a workspace window (AGENT-9): a note with the
//! selection, queued until the agent reads them with `get_messages`.

use detente_core::command::{
    Answer, AskedItem, AskedKind, Message, ProposalStatus, Selected, TourStatus,
};
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{InputEvent, Textarea, TextareaState};
use gpui::component::{ActiveTheme, Sizable, StyledExt, h_flex, v_flex};
use gpui::{AnyElement, Context, Entity, Window, div, prelude::*};

use crate::workspace::{SideTab, Workspace};

/// A message being written: the selection when it was started, and the note box.
pub struct Composing {
    pub selection: Option<Selected>,
    pub note: Entity<TextareaState>,
}

/// Where a selection is: its file and lines.
fn place(selection: &Selected) -> String {
    format!("{}:{}", selection.view.path.display(), selection.lines)
}

impl Workspace {
    /// Starts a message to the agent with the focused view's selection, focusing its note box.
    pub fn compose_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selection = self.selection(None, cx).ok();
        let note = match self.composing.take() {
            Some(composing) => composing.note,
            None => Self::note_box(window, cx),
        };
        note.update(cx, |state, cx| state.focus(window, cx));
        // A new box is not drawn yet, so focus it again once it is.
        let box_ = note.downgrade();
        window.on_next_frame(move |window, cx| {
            let _ = box_.update(cx, |state, cx| state.focus(window, cx));
        });
        self.composing = Some(Composing { selection, note });
        self.bring_side_tab(SideTab::Messages);
        cx.notify();
    }

    /// Opens the box on `message`, to go on writing it, without taking the focus.
    pub(crate) fn write_message(
        &mut self,
        message: Message,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let note = Self::note_box(window, cx);
        note.update(cx, |state, cx| state.set_value(message.note, window, cx));
        self.composing = Some(Composing {
            selection: message.selection,
            note,
        });
        cx.notify();
    }

    /// The box a message is written in, which sends it on secondary-enter.
    fn note_box(window: &mut Window, cx: &mut Context<Self>) -> Entity<TextareaState> {
        let note = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 8)
                .placeholder("Note for the agent")
        });
        cx.observe(&note, |_, _, cx| cx.notify()).detach();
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
        self.left_box();
        if let Some(view) = self.active_view().cloned() {
            window.focus(&view.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// The agent's questions, tours, and patches the user has not decided, and those they decided
    /// whose result it has not read.
    pub fn asked(&self) -> Vec<AskedItem> {
        let item = |kind, id, title: &str, pending| AskedItem {
            kind,
            id,
            title: title.lines().next().unwrap_or_default().to_owned(),
            pending,
        };
        let questions = self.questions.iter().map(|q| {
            let pending = q.answer == Answer::Pending;
            item(AskedKind::Question, q.id, &q.question.text, pending)
        });
        let tours = self.tours.iter().map(|tour| {
            let title = tour.steps.first().map_or("", |step| step.note.as_str());
            let pending = tour.status == TourStatus::Pending;
            item(AskedKind::Tour, tour.id, title, pending)
        });
        // The user's own replacements are none of the agent's.
        let patches = (self.proposals.iter().filter(|p| p.replaces.is_none())).map(|p| {
            let title = p.title.clone().unwrap_or_else(|| {
                let files = p.paths.iter().map(|path| path.display().to_string());
                files.collect::<Vec<_>>().join(", ")
            });
            // One that failed is pending, with that to tell.
            let pending = p.status == ProposalStatus::Pending && !p.failed;
            item(AskedKind::Patch, p.id, &title, pending)
        });
        (questions.chain(tours).chain(patches))
            .filter(|item| item.pending || !self.told.contains(&(item.kind, item.id)))
            .collect()
    }

    /// Notes that the agent was given the result of `kind` `id`, when it has one.
    pub(crate) fn told_result(&mut self, kind: AskedKind, id: u64) {
        let decided =
            match kind {
                AskedKind::Question => {
                    (self.questions.iter()).any(|q| q.id == id && q.answer != Answer::Pending)
                }
                AskedKind::Tour => (self.tours.iter())
                    .any(|tour| tour.id == id && tour.status != TourStatus::Pending),
                AskedKind::Patch => (self.proposals.iter())
                    .any(|p| p.id == id && p.status != ProposalStatus::Pending),
            };
        if decided {
            self.told.insert((kind, id));
        }
    }

    /// The messages queued for the agent, oldest first, leaving none. Comments written for it
    /// in diffs stop showing under their lines.
    pub fn take_messages(&mut self, cx: &mut Context<Self>) -> Vec<Message> {
        let diffs: Vec<_> = self.tabs().filter_map(|t| t.view.diff().cloned()).collect();
        for diff in diffs {
            diff.update(cx, |diff, cx| diff.agent_read(cx));
        }
        self.told_of_messages = false;
        cx.notify();
        std::mem::take(&mut self.messages)
    }

    /// Takes back the waiting message at `at` noted `note`, and with it the mark of a comment in
    /// a diff it came from. Refused once the agent has read it.
    pub fn remove_message(
        &mut self,
        at: usize,
        note: &str,
        cx: &mut Context<Self>,
    ) -> Result<Message, String> {
        self.removing_message = None;
        cx.notify();
        if self.messages.get(at).is_none_or(|m| m.note != note) {
            return Err("the agent has read that message".into());
        }
        let message = self.messages.remove(at);
        if let Some(selection) = &message.selection {
            let diffs: Vec<_> = self.tabs().filter_map(|t| t.view.diff().cloned()).collect();
            for diff in diffs {
                if diff.update(cx, |d, cx| {
                    d.forget_agent_note(&message.note, selection, cx)
                }) {
                    break;
                }
            }
        }
        Ok(message)
    }

    /// Moves the waiting message at `at` noted `note` back to the box, to change and send
    /// again. A note being written there is queued first.
    pub fn edit_message(
        &mut self,
        at: usize,
        note: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let message = self.remove_message(at, note, cx)?;
        let typed = |c: &Composing| !c.note.read(cx).value().trim().is_empty();
        if self.composing.as_ref().is_some_and(typed) {
            self.send_message(window, cx)?;
        }
        self.compose_message(window, cx);
        if let Some(composing) = &mut self.composing {
            composing.selection = message.selection;
            composing
                .note
                .update(cx, |state, cx| state.set_value(message.note, window, cx));
        }
        Ok(())
    }

    /// The waiting messages, oldest first, each with buttons to change it or take it back.
    fn waiting_messages(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let muted = cx.theme().muted_foreground;
        let rows = self.messages.iter().enumerate().map(|(at, message)| {
            let first = message.note.lines().next().filter(|line| !line.is_empty());
            let about = message.selection.as_ref().map(place);
            let confirming = (self.removing_message.as_ref())
                .is_some_and(|(i, note)| *i == at && *note == message.note);
            let said = v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_sm()
                        .child(first.unwrap_or("No note").to_owned()),
                )
                .children(about.map(|a| div().truncate().text_xs().text_color(muted).child(a)));
            let button = |name: &'static str, label: &'static str| {
                Button::new((name, at))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .debug_selector(move || format!("{name}-{at}"))
            };
            let note = message.note.clone();
            let row = h_flex().gap_1().items_start().child(said);
            if confirming {
                return row
                    .child(
                        button("confirm-remove-message", "Confirm: remove")
                            .danger()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Err(error) = this.remove_message(at, &note, cx) {
                                    this.tell(error, cx);
                                }
                            })),
                    )
                    .child(button("keep-message", "Not yet").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.removing_message = None;
                            cx.notify();
                        },
                    )))
                    .into_any_element();
            }
            let edited = note.clone();
            row.child(button("edit-message", "Edit").on_click(cx.listener(
                move |this, _, window, cx| {
                    if let Err(error) = this.edit_message(at, &edited, window, cx) {
                        this.tell(error, cx);
                    }
                },
            )))
            .child(button("remove-message", "Remove").on_click(cx.listener(
                move |this, _, _, cx| {
                    this.removing_message = Some((at, note.clone()));
                    cx.notify();
                },
            )))
            .into_any_element()
        });
        rows.collect()
    }

    /// Shows that an agent waits for the window's messages while `held` is kept.
    pub(crate) fn listen(&mut self, held: &std::rc::Rc<()>, cx: &mut Context<Self>) {
        self.listeners.retain(|wait| wait.strong_count() > 0);
        self.listeners.push(std::rc::Rc::downgrade(held));
        cx.notify();
    }

    /// Whether an agent waits for the window's messages, and so hears of one at once.
    pub fn listened_to(&self) -> bool {
        self.listeners.iter().any(|wait| wait.strong_count() > 0)
    }

    /// Notes that an agent waiting for messages was told that there are some.
    pub(crate) fn told_of_messages(&mut self, cx: &mut Context<Self>) {
        self.told_of_messages = !self.messages.is_empty();
        cx.notify();
    }

    /// Who reads the window's messages, and when.
    pub fn reader(&self, cx: &Context<Self>) -> Option<String> {
        if self.told_of_messages && !self.messages.is_empty() {
            return Some("The agent was told that you sent something.".into());
        }
        if self.listened_to() {
            return Some("An agent is waiting for what you send here.".into());
        }
        if self.session.is_some() {
            let waits = !self.messages.is_empty() || self.composing.is_some();
            return waits.then(|| {
                "The agent is not waiting for messages. It reads them when it next looks, or when \
                 you tell it to where you talk to it."
                    .into()
            });
        }
        Some(match &crate::instance::connected(cx.entity_id(), cx)[..] {
            [one] => format!("The agent of \"{one}\" reads what you send here when it next looks."),
            [] => "No agent reads this window: none is connected.".into(),
            _ => "No agent reads this window: several are connected, and it is none's. Write in \
                  the window of the one you mean."
                .into(),
        })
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
            .child(div().font_semibold().child("Message the agent"))
            .when(self.composing.is_none(), |d| {
                d.child(
                    Button::new("compose-message")
                        .ghost()
                        .xsmall()
                        .label("Send selection")
                        .tooltip_with_action(
                            "Write a message about the selected lines",
                            &crate::MessageAgent,
                            Some(crate::WORKSPACE_CONTEXT),
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.compose_message(window, cx)),
                        ),
                )
            });
        let composing = self.composing.as_ref().map(|composing| {
            let about = composing
                .selection
                .as_ref()
                .map_or_else(|| "Nothing selected".to_string(), place);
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
        let listed = self.waiting_messages(cx);
        let hint = (self.composing.is_none() && listed.is_empty()).then(|| {
            let when = match self.listened_to() {
                true => "",
                false => " It reads your messages when it next looks for them.",
            };
            (div().text_xs().text_color(muted)).child(format!(
                "Write to the agent about the lines you selected.{when}"
            ))
        });
        Some(
            v_flex()
                .id("messages")
                .flex_1()
                .min_h_0()
                .gap_2()
                .p_3()
                .child(header)
                .children((self.reader(cx)).map(|reader| {
                    div()
                        .debug_selector(|| "message-reader".into())
                        .text_xs()
                        .text_color(muted)
                        .child(reader)
                }))
                .children(hint)
                .children(composing)
                .children(waiting.map(|w| div().text_xs().text_color(muted).child(w)))
                .when(!listed.is_empty(), |d| {
                    d.child(
                        crate::chrome::section_body("waiting-messages")
                            .gap_1()
                            .children(listed),
                    )
                })
                .into_any_element(),
        )
    }
}
