//! Questions an agent asks in a workspace window (AGENT-4): a side panel showing the oldest
//! open question, its options, and a text box when it takes a text answer.

use detente_core::command::{Answer, AskedKind, Choice, Owner, Question, check_each, first_said};
use detente_core::git::Repo;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::checkbox::Checkbox;
use gpui::component::input::{InputEvent, Textarea, TextareaState};
use gpui::component::radio::Radio;
use gpui::component::{ActiveTheme, Disableable, StyledExt, h_flex, v_flex};
use gpui::{AnyElement, Context, Entity, Focusable, Window, div, prelude::*, px};

use crate::activity::Did;
use crate::chrome::{PathText, focused, written};
use crate::ids::{self, Counted};
use crate::workspace::Workspace;

/// A question asked in a window, and where it stands.
pub struct Asked {
    /// Unique within the app.
    pub id: u64,
    pub question: Question,
    pub answer: Answer,
    /// The indexes of the options chosen so far.
    pub chosen: Vec<usize>,
    /// The text answer, for a question that takes one.
    pub text: Option<Entity<TextareaState>>,
    /// The diff views showing options' patches, by option index; closed with the question.
    pub patch_views: Vec<(usize, u64)>,
    /// Whether the agent cancelled it while the user wrote an answer: it stays in the panel, with
    /// what they wrote, until they leave it, as their next letters would go to a file otherwise.
    pub kept: bool,
}

impl Asked {
    /// Whether the panel has it.
    pub(crate) fn listed(&self) -> bool {
        self.answer == Answer::Pending || self.kept
    }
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
        let shown = |option: &Choice| match &option.anchor {
            Some(anchor) => self.check_shown(anchor, cx),
            None => Ok(()),
        };
        check_each("option", &question.options, |option| &option.label, shown)?;
        let id = ids::next(Counted::Question, cx);
        // One the agent withdrew gives way unless the user is at it.
        let at_open = self.open_question().is_some_and(|open| {
            let at = |text: &Entity<TextareaState>| focused(text, window, cx);
            !open.kept || open.text.as_ref().is_some_and(at)
        });
        if !at_open {
            self.question_shown = None;
        }
        let text = question.free_text.then(|| {
            cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 8)
                    .placeholder("Your answer")
            })
        });
        if let Some(text) = &text {
            cx.observe(text, |_, _, cx| cx.notify()).detach();
            // Its secondary-enter also comes here after the window's binding, which answered it.
            cx.subscribe_in(
                text,
                window,
                move |this, text, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter {
                        secondary: true, ..
                    } if this.pending(id).is_ok() => match this.submit(id, cx) {
                        Ok(_) => this.focus_after_question(window, cx),
                        Err(error) => this.tell(error, cx),
                    },
                    InputEvent::Blur
                        if !focused(text, window, cx) && written(text, cx).is_none() =>
                    {
                        this.leave_question(id, cx);
                    }
                    _ => {}
                },
            )
            .detach();
            // What the user is typing elsewhere is not the answer.
            if !at_open && !self.writing(window) {
                window.focus(&text.focus_handle(cx), cx);
            }
        }
        self.questions.push(Asked {
            id,
            question,
            answer: Answer::Pending,
            chosen: Vec::new(),
            text,
            patch_views: Vec::new(),
            kept: false,
        });
        self.watch_lines(cx);
        cx.notify();
        Ok(id)
    }

    /// Chooses option `index` of the open question, when it has one. Without a question the key
    /// goes on to what has the focus.
    pub fn choose_open(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.open_question().map(|q| q.id) {
            Some(id) => drop(self.choose(id, index, window, cx)),
            None => cx.propagate(),
        }
    }

    /// Answers the open question, as its Answer button does. Not from another text box, which
    /// takes the key to send what is written there.
    pub fn submit_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writes_elsewhere(window, cx) {
            return;
        }
        let Some(id) = self.open_question().map(|q| q.id) else {
            return;
        };
        match self.submit(id, cx) {
            Ok(_) => self.focus_after_question(window, cx),
            Err(error) => self.tell(error, cx),
        }
    }

    /// Moves the focus on from a question closed: to the next question's text box, else the
    /// focused pane's view, else the window, so its keys keep working. It stays in another box
    /// that has it, as that of a comment: the next letters go on there.
    pub(crate) fn focus_after_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let written_in = self.writes_elsewhere(window, cx);
        self.close_option_views(window, cx);
        match written_in {
            true => cx.notify(),
            false => self.focus_question(window, cx),
        }
    }

    /// Whether a text box has the focus that is neither a question's nor the shown view's editor.
    fn writes_elsewhere(&self, window: &Window, cx: &gpui::App) -> bool {
        let of_question = (self.questions.iter())
            .filter_map(|q| q.text.as_ref())
            .any(|text| text.focus_handle(cx).is_focused(window));
        let of_view =
            (self.active_view()).is_some_and(|view| view.focus_handle(cx).is_focused(window));
        crate::chrome::in_text(window) && !of_question && !of_view
    }

    /// Gives the keys to the text box of the question shown, else to the focused pane's view.
    fn focus_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.open_question().and_then(|q| q.text.clone()) {
            Some(text) => window.focus(&text.focus_handle(cx), cx),
            None => self.focus_shown(window, cx),
        }
    }

    /// Focuses the focused pane's view, else the window, so its keys keep working once a box
    /// that had the focus is gone.
    pub(crate) fn focus_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at_view =
            (self.active_view()).is_some_and(|view| view.focus_handle(cx).is_focused(window));
        if !at_view {
            self.left_box();
        }
        let shown = self
            .panes()
            .into_iter()
            .any(|p| p.id == self.focused && !p.tabs.is_empty());
        if shown {
            let _ = self.focus_view(None, Some(self.focused), window, cx);
        } else if let Some(focus) = &self.focus {
            window.focus(focus, cx);
        }
    }

    /// Closes the diff views showing the patches of closed questions' options.
    pub fn close_option_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let views: Vec<u64> = self
            .questions
            .iter_mut()
            .filter(|q| q.answer != Answer::Pending)
            .flat_map(|q| std::mem::take(&mut q.patch_views))
            .map(|(_, view)| view)
            .collect();
        for view in views {
            if self.tabs().any(|t| t.id == view)
                && let Err(error) = self.close(view, window, cx)
            {
                log::warn!("{error}");
            }
        }
    }

    /// Shows the patch of option `index` of question `id` as a diff of the work tree before
    /// and after it, in the view already showing it when that is still open.
    fn show_option_patch(
        &mut self,
        id: u64,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let asked = self.pending(id)?;
        let Some(option) = asked.question.options.get(index) else {
            return Err(format!("no option {index}"));
        };
        let Some(patch) = option.patch.clone() else {
            return Ok(());
        };
        let label = format!("option: {}", option.label);
        let shown = asked
            .patch_views
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, view)| *view);
        if let Some(view) = shown
            && self.tabs().any(|t| t.id == view)
        {
            return self.keep_box(false, window, cx, |this, window, cx| {
                this.focus_view(Some(view), None, window, cx)
            });
        }
        let asked = self.next_show();
        let reading = cx.background_spawn(async move {
            let repo = Repo::discover(&patch.repo).map_err(|e| e.to_string())?;
            let (base, proposed) = repo.patch_trees(&patch.patch).map_err(|e| e.to_string())?;
            let read = crate::diff::Read::new(&repo, &base, Some(&proposed), None)?;
            Ok::<_, String>((repo, base, proposed, read))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Its views closed with a question answered meanwhile.
                if this.shows_asked != asked || this.pending(id).is_err() {
                    return;
                }
                let shown = read.and_then(|(repo, base, proposed, read)| {
                    // The user may be writing the answer meanwhile.
                    let view = this.keep_box(false, window, cx, |this, window, cx| {
                        let (rev, read) = (Some(proposed), Some(read));
                        this.open_diff_read(repo, None, base, rev, read, None, window, cx)
                    })?;
                    this.keep_option_view(id, index, label, view, cx)
                });
                if let Err(error) = shown {
                    this.tell(format!("could not show option {}: {error}", index + 1), cx);
                }
            });
        })
        .detach();
        Ok(())
    }

    /// Titles view `view` with `label` and keeps it as the one showing option `index`'s patch.
    fn keep_option_view(
        &mut self,
        id: u64,
        index: usize,
        label: String,
        view: u64,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(diff) = self.diff(view) {
            diff.update(cx, |diff, cx| {
                diff.label = Some(label);
                cx.notify();
            });
        }
        let asked = self.pending(id)?;
        asked.patch_views.retain(|(i, _)| *i != index);
        asked.patch_views.push((index, view));
        Ok(())
    }

    /// The open question's actions on `root`: ChooseOption1 to ChooseOption9 choose an option,
    /// secondary-enter answers, and DismissQuestion dismisses it.
    pub(crate) fn question_keys(&self, root: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        use crate::{
            AnswerQuestion, ChooseOption1, ChooseOption2, ChooseOption3, ChooseOption4,
            ChooseOption5, ChooseOption6, ChooseOption7, ChooseOption8, ChooseOption9,
        };
        macro_rules! choose {
            ($root:expr, $($action:ident => $index:expr),*) => {
                $root$(.on_action(cx.listener(|this, _: &$action, window, cx| {
                    this.choose_open($index, window, cx)
                })))*
            };
        }
        choose!(root, ChooseOption1 => 0, ChooseOption2 => 1, ChooseOption3 => 2,
            ChooseOption4 => 3, ChooseOption5 => 4, ChooseOption6 => 5, ChooseOption7 => 6,
            ChooseOption8 => 7, ChooseOption9 => 8)
        .on_action(cx.listener(|this, _: &AnswerQuestion, window, cx| this.submit_open(window, cx)))
        .on_action(cx.listener(|this, _: &crate::DismissQuestion, window, cx| {
            if let Some(id) = this.open_question().map(|q| q.id) {
                this.dismiss_and_refocus(id, window, cx);
            }
        }))
    }

    /// Dismisses question `id` for the user, or closes it when the agent withdrew it. They go on
    /// with the next one or the view.
    fn dismiss_and_refocus(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let closed = match self.leave_question(id, cx) {
            true => Ok(()),
            false => self.dismiss(id, cx).map(drop),
        };
        match closed {
            Ok(()) => self.focus_after_question(window, cx),
            Err(error) => self.tell(error, cx),
        }
    }

    /// Where question `id` stands.
    pub fn answer(&self, id: u64) -> Result<Answer, String> {
        self.questions
            .iter()
            .find(|q| q.id == id)
            .map(|q| q.answer.clone())
            .ok_or(format!("no question {id}"))
    }

    /// The question shown, of those not yet answered, dismissed, or cancelled: the one stepped
    /// to while it is open, else the oldest, else one kept.
    pub fn open_question(&self) -> Option<&Asked> {
        let chosen = (self.question_shown)
            .and_then(|id| self.questions.iter().find(|q| q.id == id))
            .filter(|q| q.listed());
        let pending = |q: &&Asked| q.answer == Answer::Pending;
        chosen
            .or_else(|| self.questions.iter().find(pending))
            .or_else(|| self.questions.iter().find(|q| q.kept))
    }

    /// Shows the open question `by` after the shown one, around the ends, and gives its box the
    /// focus.
    pub fn step_question(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let open: Vec<u64> = (self.questions.iter())
            .filter(|q| q.listed())
            .map(|q| q.id)
            .collect();
        let shown = self.open_question().map(|q| q.id);
        let Some(at) = open.iter().position(|&id| Some(id) == shown) else {
            return;
        };
        let next = (at as isize + by).rem_euclid(open.len() as isize);
        self.show_question(open[next as usize], window, cx);
    }

    /// Shows question `id` while it is open, and gives its box the focus.
    pub(crate) fn show_question(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.question_shown = Some(id);
        self.focus_question(window, cx);
        cx.notify();
    }

    fn pending(&mut self, id: u64) -> Result<&mut Asked, String> {
        let asked = self
            .questions
            .iter_mut()
            .find(|q| q.id == id)
            .ok_or(format!("no question {id}"))?;
        match asked.answer {
            Answer::Pending => Ok(asked),
            Answer::Cancelled { .. } => Err("the agent withdrew the question".into()),
            _ => Err(format!("question {id} is closed")),
        }
    }

    /// Cancels question `id` for the agent if it is still open, keeping it in the panel while the
    /// user is at its box or wrote there ([`Asked::kept`]). The views of its patches close, held
    /// as other moves of the agent's are (`by_agent`). Returns where it stands.
    pub fn cancel_question(
        &mut self,
        id: u64,
        by_agent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Answer, String> {
        let shown = self.open_question().is_some_and(|q| q.id == id);
        if let Ok(asked) = self.pending(id) {
            let text = asked.text.as_ref().and_then(|text| written(text, cx));
            let at = |text: &Entity<TextareaState>| focused(text, window, cx);
            let kept = text.is_some() || asked.text.as_ref().is_some_and(at);
            asked.kept = kept;
            self.settle_question(id, Answer::Cancelled { text }, Owner::Agent, cx)?;
            if kept && shown {
                self.question_shown = Some(id);
            }
            self.moving(by_agent, window, cx, |this, window, cx| {
                this.keep_box(false, window, cx, Self::close_option_views)
            });
        }
        self.answer(id)
    }

    /// Takes question `id` out of the panel when it is kept there. Returns whether it was.
    fn leave_question(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let kept = self.questions.iter_mut().find(|q| q.id == id && q.kept);
        let Some(asked) = kept else {
            return false;
        };
        asked.kept = false;
        cx.notify();
        true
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
        let patch = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if let Err(error) = this.show_option_patch(id, index, window, cx) {
                this.tell(format!("could not show option {}: {error}", index + 1), cx);
            }
        };
        match anchor {
            // The patch goes on top once the anchor shows.
            Some(anchor) => self.show_place(anchor, window, cx, move |this, shown, window, cx| {
                if let Err(error) = shown {
                    this.tell(format!("could not show option {}: {error}", index + 1), cx);
                }
                patch(this, window, cx);
            }),
            None => patch(self, window, cx),
        }
        cx.notify();
        Ok(())
    }

    /// Answers question `id` with the options chosen and the text written.
    pub fn submit(&mut self, id: u64, cx: &mut Context<Self>) -> Result<Answer, String> {
        let asked = self.pending(id)?;
        let text = asked.text.as_ref().and_then(|text| written(text, cx));
        if asked.chosen.is_empty() && text.is_none() {
            return Err("choose an option or write an answer".into());
        }
        let mut chosen = asked.chosen.clone();
        chosen.sort_unstable();
        let labels = chosen
            .iter()
            .map(|&i| asked.question.options[i].label.clone())
            .collect();
        let answer = Answer::Answered {
            chosen,
            labels,
            text,
        };
        self.settle_question(id, answer, Owner::User, cx)
    }

    /// Closes question `id` with `answer`, which the activity list has then.
    fn settle_question(
        &mut self,
        id: u64,
        answer: Answer,
        owner: Owner,
        cx: &mut Context<Self>,
    ) -> Result<Answer, String> {
        let asked = self.pending(id)?;
        let said = match &answer {
            Answer::Answered { labels, text, .. } => {
                let text = text.as_deref().and_then(|text| text.lines().next());
                let said: Vec<&str> = labels.iter().map(String::as_str).chain(text).collect();
                said.join(", ")
            }
            Answer::Cancelled { .. } => "withdrawn".into(),
            _ => "dismissed".into(),
        };
        // The place of the option chosen, else that of the first with one.
        let options = &asked.question.options;
        let chosen = asked.chosen.iter().min().map(|&i| &options[i]);
        let place = chosen
            .into_iter()
            .chain(options)
            .find_map(|option| option.anchor.clone());
        let settled = Did::Settled {
            kind: AskedKind::Question,
            id,
            title: first_said(&asked.question.text).unwrap_or_default(),
            said,
            place,
        };
        asked.answer = answer.clone();
        self.record_apart(settled, owner, cx);
        Ok(answer)
    }

    /// Closes question `id` without an answer.
    pub fn dismiss(&mut self, id: u64, cx: &mut Context<Self>) -> Result<Answer, String> {
        self.settle_question(id, Answer::Dismissed, Owner::User, cx)
    }

    /// The panel showing the open question shown, if any.
    pub(crate) fn question_panel(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let asked = self.open_question()?;
        let theme = cx.theme();
        let (muted, active) = (theme.muted_foreground, theme.list_active);
        let id = asked.id;
        let listed = || self.questions.iter().filter(|q| q.listed());
        let open = listed().count();
        let at = listed().position(|q| q.id == id).unwrap_or_default();
        let previous = cx.listener(|this, _, window, cx| this.step_question(-1, window, cx));
        let next = cx.listener(|this, _, window, cx| this.step_question(1, window, cx));
        let keys = option_keys(window, cx);
        let options = asked
            .question
            .options
            .iter()
            .enumerate()
            .map(|(i, option)| {
                let chosen = asked.chosen.contains(&i);
                // Only shows the choice: a click anywhere on the row makes it.
                let mark = match asked.question.multiple {
                    true => Checkbox::new(("option-mark", i))
                        .checked(chosen)
                        .tab_stop(false)
                        .into_any_element(),
                    false => Radio::new(("option-mark", i))
                        .checked(chosen)
                        .tab_stop(false)
                        .into_any_element(),
                };
                let place = option.anchor.as_ref().map(|a| {
                    let rev = a
                        .rev
                        .as_deref()
                        .map(|r| format!(" @ {}", crate::short_rev(r)))
                        .unwrap_or_default();
                    format!("{}{rev}", a.describe())
                });
                let place = place.or(option.patch.as_ref().map(|_| "a patch".to_string()));
                h_flex()
                    .id(("option", i))
                    .gap_2()
                    .items_start()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .when(chosen, |d| d.bg(active))
                    .hover(|d| d.bg(active))
                    .child(
                        div()
                            .debug_selector(move || format!("option-mark-{i}"))
                            .pt(px(3.))
                            .child(mark),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(crate::chrome::title(&option.label, cx))
                            .children(place.map(|p| {
                                (div().truncate_path().text_xs().text_color(muted)).child(p)
                            })),
                    )
                    .children(keys.get(i).cloned().flatten().map(|keys| {
                        div()
                            .debug_selector(move || format!("option-keys-{i}"))
                            .flex_none()
                            .text_xs()
                            .text_color(muted)
                            .child(keys)
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Err(error) = this.choose(id, i, window, cx) {
                            this.tell(error, cx);
                        }
                    }))
            });
        let ready = !asked.chosen.is_empty()
            || (asked.text.as_ref()).is_some_and(|text| written(text, cx).is_some());
        let withdrawn = asked.text.as_ref().filter(|_| asked.kept).map(|text| {
            let close = cx.listener(move |this, _, window, cx| {
                this.dismiss_and_refocus(id, window, cx);
            });
            crate::chrome::withdrawn("The agent withdrew this question", text, close, cx)
        });
        Some(
            v_flex()
                .id("question")
                .flex_1()
                .min_h_0()
                .gap_3()
                .p_3()
                .child(
                    h_flex()
                        .justify_between()
                        .text_sm()
                        .child(div().font_semibold().child("Question"))
                        .when(open > 1, |d| {
                            d.child(crate::chrome::pager("question", at, open, previous, next))
                        }),
                )
                .child(
                    crate::chrome::section_body(("question-body", id))
                        .gap_3()
                        .child(crate::markdown::text(
                            ("question-text", id),
                            &asked.question.text,
                        ))
                        .when(!asked.kept, |body| {
                            body.child(v_flex().gap_1().children(options))
                        }),
                )
                .child(withdrawn.unwrap_or_else(|| {
                    crate::chrome::section_foot(cx)
                        .children(asked.text.as_ref().map(Textarea::new))
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("answer")
                                        .primary()
                                        .label("Answer")
                                        .disabled(!ready)
                                        .debug_selector(|| "answer".into())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            match this.submit(id, cx) {
                                                Ok(_) => this.focus_after_question(window, cx),
                                                Err(error) => this.tell(error, cx),
                                            }
                                        })),
                                )
                                .child(Button::new("dismiss").ghost().label("Dismiss").on_click(
                                    cx.listener(move |this, _, window, cx| {
                                        this.dismiss_and_refocus(id, window, cx)
                                    }),
                                ))
                                .child(crate::chrome::send_hint(cx)),
                        )
                }))
                .into_any_element(),
        )
    }
}

/// The keys bound to choosing each of the first nine options, as the platform writes them.
fn option_keys(window: &Window, cx: &gpui::App) -> Vec<Option<String>> {
    use crate::{
        ChooseOption1, ChooseOption2, ChooseOption3, ChooseOption4, ChooseOption5, ChooseOption6,
        ChooseOption7, ChooseOption8, ChooseOption9,
    };
    let actions: [&dyn gpui::Action; 9] = [
        &ChooseOption1,
        &ChooseOption2,
        &ChooseOption3,
        &ChooseOption4,
        &ChooseOption5,
        &ChooseOption6,
        &ChooseOption7,
        &ChooseOption8,
        &ChooseOption9,
    ];
    let context = gpui::KeyContext::parse(crate::WORKSPACE_CONTEXT).ok();
    actions
        .map(|action| {
            let binding = window
                .highest_precedence_binding_for_action_in_context(action, context.clone()?)?;
            Some(crate::palette::binding_text(&binding, cx))
        })
        .into()
}
