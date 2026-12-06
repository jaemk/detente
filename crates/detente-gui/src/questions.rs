//! Questions an agent asks in a workspace window (AGENT-4): a side panel showing the oldest
//! open question, its options, and a text box when it takes a text answer.

use detente_core::command::{Answer, Question};
use detente_core::git::Repo;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Textarea, TextareaState};
use gpui::component::{ActiveTheme, Disableable, h_flex, v_flex};
use gpui::{AnyElement, Context, Entity, Focusable, Window, div, prelude::*, px};

use crate::workspace::Workspace;

/// A question asked in a window, and where it stands.
pub struct Asked {
    /// Unique within the window.
    pub id: u64,
    pub question: Question,
    pub answer: Answer,
    /// The indexes of the options chosen so far.
    pub chosen: Vec<usize>,
    /// The text answer, for a question that takes one.
    pub text: Option<Entity<TextareaState>>,
}

impl Workspace {
    /// Shows `question` in the window. Anchors' paths are relative to their repository.
    pub fn ask(
        &mut self,
        question: Question,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        if let Some(problem) = question.problem() {
            return Err(problem.into());
        }
        let id = self.next_question;
        self.next_question += 1;
        let text = question.free_text.then(|| {
            cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 8)
                    .placeholder("Your answer")
            })
        });
        if let Some(text) = &text {
            cx.observe(text, |_, _, cx| cx.notify()).detach();
            if self.open_question().is_none() {
                window.focus(&text.focus_handle(cx), cx);
            }
        }
        self.questions.push(Asked {
            id,
            question,
            answer: Answer::Pending,
            chosen: Vec::new(),
            text,
        });
        cx.notify();
        Ok(id)
    }

    /// Where question `id` stands.
    pub fn answer(&self, id: u64) -> Result<Answer, String> {
        self.questions
            .iter()
            .find(|q| q.id == id)
            .map(|q| q.answer.clone())
            .ok_or(format!("no question {id}"))
    }

    /// The oldest question not yet answered, dismissed, or cancelled.
    pub fn open_question(&self) -> Option<&Asked> {
        self.questions.iter().find(|q| q.answer == Answer::Pending)
    }

    fn pending(&mut self, id: u64) -> Result<&mut Asked, String> {
        let asked = self
            .questions
            .iter_mut()
            .find(|q| q.id == id)
            .ok_or(format!("no question {id}"))?;
        match asked.answer {
            Answer::Pending => Ok(asked),
            _ => Err(format!("question {id} is closed")),
        }
    }

    /// Cancels question `id` if it is still open. Returns where it stands.
    pub fn cancel_question(&mut self, id: u64, cx: &mut Context<Self>) -> Result<Answer, String> {
        if let Ok(asked) = self.pending(id) {
            asked.answer = Answer::Cancelled;
            cx.notify();
        }
        self.answer(id)
    }

    /// Chooses option `index` of question `id` (toggles it, for a question of several), and
    /// shows the option's anchor.
    pub fn choose(
        &mut self,
        id: u64,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let asked = self.pending(id)?;
        let anchor = asked
            .question
            .options
            .get(index)
            .ok_or(format!("no option {index}"))?
            .anchor
            .clone();
        if !asked.question.multiple {
            asked.chosen = vec![index];
        } else if let Some(at) = asked.chosen.iter().position(|&i| i == index) {
            asked.chosen.remove(at);
        } else {
            asked.chosen.push(index);
        }
        if let Some(anchor) = anchor {
            let shown = Repo::discover(&anchor.repo)
                .map_err(|e| e.to_string())
                .and_then(|repo| {
                    self.open(
                        repo,
                        anchor.rev,
                        anchor.path,
                        anchor.lines,
                        None,
                        window,
                        cx,
                    )
                });
            if let Err(error) = shown {
                log::warn!("could not show option {index}: {error}");
            }
        }
        cx.notify();
        Ok(())
    }

    /// Answers question `id` with the options chosen and the text written.
    pub fn submit(&mut self, id: u64, cx: &mut Context<Self>) -> Result<Answer, String> {
        let asked = self.pending(id)?;
        let text = asked
            .text
            .as_ref()
            .map(|t| t.read(cx).value().trim().to_owned())
            .filter(|t| !t.is_empty());
        if asked.chosen.is_empty() && text.is_none() {
            return Err("choose an option or write an answer".into());
        }
        let mut chosen = asked.chosen.clone();
        chosen.sort_unstable();
        let labels = chosen
            .iter()
            .map(|&i| asked.question.options[i].label.clone())
            .collect();
        asked.answer = Answer::Answered {
            chosen,
            labels,
            text,
        };
        cx.notify();
        self.answer(id)
    }

    /// Closes question `id` without an answer.
    pub fn dismiss(&mut self, id: u64, cx: &mut Context<Self>) -> Result<Answer, String> {
        self.pending(id)?.answer = Answer::Dismissed;
        cx.notify();
        self.answer(id)
    }

    /// The panel showing the oldest open question, if any.
    pub(crate) fn question_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let asked = self.open_question()?;
        let theme = cx.theme();
        let (border, muted, active, bg) = (
            theme.border,
            theme.muted_foreground,
            theme.list_active,
            theme.sidebar,
        );
        let id = asked.id;
        let open = self
            .questions
            .iter()
            .filter(|q| q.answer == Answer::Pending)
            .count();
        let options = asked
            .question
            .options
            .iter()
            .enumerate()
            .map(|(i, option)| {
                let chosen = asked.chosen.contains(&i);
                let mark = match (asked.question.multiple, chosen) {
                    (true, true) => "[x]",
                    (true, false) => "[ ]",
                    (false, true) => "(*)",
                    (false, false) => "( )",
                };
                let place = option.anchor.as_ref().map(|a| {
                    let lines = a
                        .lines
                        .map(|l| format!(":{}-{}", l.start, l.end))
                        .unwrap_or_default();
                    let rev = a
                        .rev
                        .as_deref()
                        .map(|r| format!(" @ {r}"))
                        .unwrap_or_default();
                    format!("{}{lines}{rev}", a.path.display())
                });
                h_flex()
                    .id(("option", i))
                    .gap_2()
                    .items_start()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .when(chosen, |d| d.bg(active))
                    .hover(|d| d.bg(active))
                    .child(div().font_family("monospace").child(mark))
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(option.label.clone())
                            .children(place.map(|p| div().text_xs().text_color(muted).child(p))),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Err(error) = this.choose(id, i, window, cx) {
                            log::warn!("{error}");
                        }
                    }))
            });
        let ready = !asked.chosen.is_empty()
            || asked
                .text
                .as_ref()
                .is_some_and(|t| !t.read(cx).value().trim().is_empty());
        Some(
            v_flex()
                .id("question")
                .w(px(360.))
                .h_full()
                .flex_none()
                .gap_3()
                .p_3()
                .bg(bg)
                .border_l_1()
                .border_color(border)
                .overflow_y_scroll()
                .child(
                    h_flex()
                        .justify_between()
                        .text_sm()
                        .text_color(muted)
                        .child("Question")
                        .when(open > 1, |d| d.child(format!("{open} open"))),
                )
                .child(div().whitespace_normal().child(asked.question.text.clone()))
                .child(v_flex().gap_1().children(options))
                .children(asked.text.as_ref().map(Textarea::new))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("answer")
                                .primary()
                                .label("Answer")
                                .disabled(!ready)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Err(error) = this.submit(id, cx) {
                                        log::warn!("{error}");
                                    }
                                })),
                        )
                        .child(Button::new("dismiss").ghost().label("Dismiss").on_click(
                            cx.listener(move |this, _, _, cx| {
                                if let Err(error) = this.dismiss(id, cx) {
                                    log::warn!("{error}");
                                }
                            }),
                        )),
                )
                .into_any_element(),
        )
    }
}
