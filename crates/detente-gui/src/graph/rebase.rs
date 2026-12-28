//! The commits of an interactive rebase (GITOPS-5), edited in the commit graph's tab: listed
//! oldest first, as they will be made, to reorder, reword, join, and drop before it starts.

use detente_core::operation::Started;
use detente_core::rebase::{Action, Plan, Step};
use gpui::component::Disableable as _;
use gpui::component::checkbox::Checkbox;
use gpui::component::input::{Escape, InputEvent, Textarea, TextareaState};
use gpui::{EventEmitter, FontWeight, SharedString};

use super::*;
use crate::{
    Cancel, DropCommit, FixupCommit, MoveBranches, MoveCommitDown, MoveCommitUp, PickCommit,
    REBASE_CONTEXT, RewordCommit, SquashCommit, StartRebase,
};

/// What a rebase started here came to, for the window to say, to show its conflicts, or to ask
/// about the changes in its way.
pub struct Rebased(pub Started);

impl EventEmitter<Rebased> for GraphView {}

/// The commits being edited.
pub struct Planning {
    pub plan: Plan,
    /// As they were read.
    read: Plan,
    pub selected: usize,
    /// The message being written, for the commit with this hash.
    pub wording: Option<(String, Entity<TextareaState>)>,
    pub running: bool,
    pub error: Option<String>,
    scroll: UniformListScrollHandle,
}

impl Planning {
    fn new(plan: Plan) -> Self {
        Planning {
            read: plan.clone(),
            plan,
            selected: 0,
            wording: None,
            running: false,
            error: None,
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Whether the message in the box is another than the one it was opened with.
    fn is_writing(&self, cx: &gpui::App) -> bool {
        self.wording.as_ref().is_some_and(|(hash, input)| {
            let step = self.plan.steps.iter().find(|step| step.hash == *hash);
            let had = step.map(|step| match &step.action {
                Action::Reword(message) => message,
                _ => &step.message,
            });
            had.is_none_or(|had| input.read(cx).value().trim() != had.trim())
        })
    }

    /// Moves the commit at `from` to `to`, which stays selected.
    fn shift(&mut self, from: usize, to: usize) {
        if from.max(to) < self.plan.steps.len() {
            let step = self.plan.steps.remove(from);
            self.plan.steps.insert(to, step);
            self.selected = to;
            self.scroll.scroll_to_item(to, ScrollStrategy::Nearest);
        }
    }
}

/// A commit being dragged to another place.
#[derive(Clone)]
struct DraggedStep {
    from: usize,
    subject: String,
}

impl Render for DraggedStep {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_3()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.list_active)
            .text_color(theme.foreground)
            .child(crate::truncate(
                &crate::chrome::plain_title(&self.subject),
                60,
            ))
    }
}

fn name(action: &Action) -> &'static str {
    match action {
        Action::Pick => "pick",
        Action::Reword(_) => "reword",
        Action::Squash => "squash",
        Action::Fixup => "fixup",
        Action::Drop => "drop",
    }
}

impl GraphView {
    /// Lists the commits from `from` on, or those the branch's upstream does not have. Commits
    /// listed already stay when they were edited.
    pub fn plan_from(&mut self, from: Option<String>, cx: &mut Context<Self>) {
        let kept = |p: &Planning| p.running || p.wording.is_some() || p.plan != p.read;
        if self.planning.as_ref().is_some_and(kept) {
            return;
        }
        let repo = self.repo.clone();
        let reading = cx.background_spawn(async move { repo.rebase_plan(from.as_deref()) });
        cx.spawn(async move |this, cx| {
            let plan = reading.await;
            let _ = this.update(cx, |this, cx| {
                match plan {
                    Ok(plan) => {
                        this.error = None;
                        this.planning = Some(Planning::new(plan));
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Changes the commits listed with `edit`, unless they are being rebased.
    fn edit(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Planning)) {
        if let Some(planning) = self.planning.as_mut().filter(|p| !p.running) {
            planning.error = None;
            edit(planning);
            cx.notify();
        }
    }

    fn set_action(&mut self, action: Action, cx: &mut Context<Self>) {
        self.edit(cx, |planning| {
            if let Some(step) = planning.plan.steps.get_mut(planning.selected) {
                step.action = action;
            }
        });
    }

    /// Moves the other branches at the commits along, or leaves them, when there are some.
    fn move_branches(&mut self, cx: &mut Context<Self>) {
        self.edit(cx, |planning| {
            if !planning.plan.others().is_empty() {
                planning.plan.moves_branches ^= true;
            }
        });
    }

    fn select_step(&mut self, by: isize, cx: &mut Context<Self>) {
        self.edit(cx, |planning| {
            let last = planning.plan.steps.len().saturating_sub(1);
            planning.selected = planning.selected.saturating_add_signed(by).min(last);
            let selected = planning.selected;
            (planning.scroll).scroll_to_item(selected, ScrollStrategy::Nearest);
        });
    }

    fn move_step(&mut self, by: isize, cx: &mut Context<Self>) {
        self.edit(cx, |planning| {
            if let Some(to) = planning.selected.checked_add_signed(by) {
                planning.shift(planning.selected, to);
            }
        });
    }

    /// Whether commits listed were edited, or a message is being written, and not rebased yet.
    pub(crate) fn has_edited_plan(&self, cx: &gpui::App) -> bool {
        (self.planning.as_ref().filter(|p| !p.running))
            .is_some_and(|p| p.plan != p.read || p.is_writing(cx))
    }

    /// Opens a box with the selected commit's message; secondary-enter in it takes it.
    fn reword(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What is written in the box of another commit is that one's.
        if self
            .planning
            .as_ref()
            .is_some_and(|p| !p.running && p.is_writing(cx))
        {
            self.reworded(window, cx);
        }
        let Some(planning) = self.planning.as_mut().filter(|p| !p.running) else {
            return;
        };
        let Some(step) = planning.plan.steps.get(planning.selected) else {
            return;
        };
        let text = match &step.action {
            Action::Reword(message) => message.clone(),
            _ => step.message.clone(),
        };
        let input = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx).auto_grow(3, 12);
            state.set_value(text, window, cx);
            state
        });
        cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter {
                secondary: true, ..
            } = event
            {
                this.reworded(window, cx);
            }
        })
        .detach();
        input.update(cx, |state, cx| state.focus(window, cx));
        // A new box is not drawn yet, so focus it again once it is.
        let box_ = input.downgrade();
        window.on_next_frame(move |window, cx| {
            let _ = box_.update(cx, |state, cx| state.focus(window, cx));
        });
        planning.wording = Some((step.hash.clone(), input));
        cx.notify();
    }

    /// Takes the message written, for the commit it was opened for.
    fn reworded(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wording = self.planning.as_mut().and_then(|p| p.wording.take());
        if let Some((hash, input)) = wording {
            let message = input.read(cx).value().trim().to_owned();
            self.edit(cx, |planning| {
                let mut steps = planning.plan.steps.iter_mut();
                if let Some(step) = steps.find(|step| step.hash == hash) {
                    step.action = match message == step.message {
                        true => Action::Pick,
                        false => Action::Reword(message),
                    };
                }
            });
            window.focus(&self.focus, cx);
        }
    }

    fn close_wording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(planning) = &mut self.planning {
            planning.wording = None;
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Shows the graph again.
    fn stop_planning(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.planning.as_ref().is_some_and(|p| !p.running) {
            self.planning = None;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// Rebases the commits as listed, off the UI thread. They stay listed when it fails.
    pub fn start_rebase(&mut self, cx: &mut Context<Self>) {
        self.rebase(false, cx)
    }

    /// [`Self::start_rebase`], when told to `stash` with the changes in its way set aside.
    pub(super) fn rebase(&mut self, stash: bool, cx: &mut Context<Self>) {
        let Some(planning) = self.planning.as_mut().filter(|p| !p.running) else {
            return;
        };
        planning.error = planning.plan.problem().map(str::to_owned);
        // A message being written would be left out.
        if planning.wording.is_some() {
            planning.error = Some("finish the message first".into());
        }
        cx.notify();
        if planning.error.is_some() {
            return;
        }
        planning.running = true;
        let (repo, plan) = (self.repo.clone(), planning.plan.clone());
        let label = "Rebasing...";
        let of = repo.clone();
        let rebasing = match stash {
            true => {
                let work =
                    async move { repo.with_changes_aside("rebase", |repo| repo.rebase(&plan)) };
                let went = |done: &_| matches!(done, Ok(Started::Done(_)));
                crate::busy::steps(label, false, cx, work, went)
            }
            false => crate::busy::spawn(label, cx, async move { repo.rebase(&plan) }),
        };
        cx.spawn(async move |this, cx| {
            let done = rebasing.await;
            let late = match &done {
                Ok(done) => crate::branches::late(done),
                Err(error) => Some(error.clone()),
            };
            let late = crate::branches::told_in_front(late, &of);
            let told = this.update(cx, |this, cx| {
                match done {
                    Ok(Started::WouldLose) => {
                        if let Some(planning) = &mut this.planning {
                            planning.running = false;
                        }
                        cx.emit(Rebased(Started::WouldLose));
                    }
                    Ok(started) => {
                        this.planning = None;
                        this.read(cx);
                        cx.emit(Rebased(started));
                    }
                    Err(error) => {
                        if let Some(planning) = &mut this.planning {
                            planning.running = false;
                            planning.error = Some(error);
                        }
                    }
                }
                cx.notify();
            });
            if told.is_err() {
                late(cx);
            }
        })
        .detach();
    }

    fn open_step_menu(
        &mut self,
        at: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(cx, |planning| planning.selected = at);
        window.focus(&self.focus, cx);
        let plan = self.planning.as_ref().map(|p| &p.plan);
        let branches = plan.filter(|plan| !plan.others().is_empty());
        let branches = branches.map(|plan| match plan.moves_branches {
            true => "Leave the Branches",
            false => "Move the Branches Along",
        });
        let menu = NativeMenu::new()
            .menu("Pick", Box::new(PickCommit))
            .menu("Reword...", Box::new(RewordCommit))
            .menu("Squash into the One Before", Box::new(SquashCommit))
            .menu("Fixup the One Before", Box::new(FixupCommit))
            .menu("Drop", Box::new(DropCommit))
            .separator()
            .menu("Move Up", Box::new(MoveCommitUp))
            .menu("Move Down", Box::new(MoveCommitDown))
            .separator();
        let menu = match branches {
            Some(title) => menu.menu(title, Box::new(MoveBranches)).separator(),
            None => menu,
        };
        menu.menu("Show Changes", Box::new(Confirm))
            .show(event.position, window, cx);
        // Else the view around takes the focus back from the menu, and the keys with it.
        cx.stop_propagation();
    }

    fn step_row(&self, at: usize, step: &Step, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.planning.as_ref().is_some_and(|p| p.selected == at);
        let theme = cx.theme();
        let (muted, active, hover) = (theme.muted_foreground, theme.list_active, theme.list_hover);
        let primary = theme.primary;
        let color = match step.action {
            Action::Pick => muted,
            Action::Reword(_) => theme.blue,
            Action::Squash | Action::Fixup => theme.yellow,
            Action::Drop => theme.red,
        };
        let joined = matches!(step.action, Action::Squash | Action::Fixup);
        let dropped = step.action == Action::Drop;
        let subject = SharedString::from(step.subject().to_owned());
        let dragged = DraggedStep {
            from: at,
            subject: subject.to_string(),
        };
        h_flex()
            .id(("step", at))
            .debug_selector(move || format!("step-{at}"))
            .h(px(ROW))
            .w_full()
            .px_3()
            .gap_2()
            .hover(|d| d.bg(hover))
            .when(selected, |d| d.bg(active))
            .child(
                div()
                    .id(("step-action", at))
                    .debug_selector(move || format!("step-action-{at}"))
                    .flex_none()
                    .w(px(64.))
                    .px_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(color)
                    .hover(|d| d.bg(crate::chrome::tint(color, 0.15)))
                    .child(name(&step.action))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event, window, cx| {
                            cx.stop_propagation();
                            this.open_step_menu(at, event, window, cx)
                        }),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .text_color(muted)
                    .child(crate::short_rev(&step.hash)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(joined, |d| d.pl_4().text_color(muted))
                    .when(dropped, |d| d.line_through().text_color(muted))
                    .child(crate::chrome::title(&subject, cx)),
            )
            .children(step.branches.iter().map(|branch| {
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(theme.green)
                    .child(crate::truncate(branch, 40))
            }))
            .when(step.pushed, |d| {
                d.child(Icon::new(IconName::Cloud).xsmall().text_color(muted))
            })
            .child(
                div()
                    .flex_none()
                    .w(px(140.))
                    .truncate()
                    .text_xs()
                    .text_color(muted)
                    .child(step.author.clone()),
            )
            .on_drag(dragged, |step, _, _, cx| cx.new(|_| step.clone()))
            .drag_over::<DraggedStep>(move |style, step, _, _| match step.from < at {
                true => style.border_b_2().border_color(primary),
                false => style.border_t_2().border_color(primary),
            })
            .on_drop(cx.listener(move |this, step: &DraggedStep, _, cx| {
                let from = step.from;
                this.edit(cx, |planning| planning.shift(from, at));
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event, window, cx| {
                    this.open_step_menu(at, event, window, cx)
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.edit(cx, |planning| planning.selected = at);
            }))
            .into_any_element()
    }

    /// The box the selected commit's message is written in.
    fn wording_box(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (hash, input) = self.planning.as_ref()?.wording.as_ref()?;
        let theme = cx.theme();
        let heading = h_flex()
            .gap_2()
            .text_xs()
            .child(
                div()
                    .flex_1()
                    .text_color(theme.muted_foreground)
                    .child(format!("Message of {}", crate::short_rev(hash))),
            )
            .child(
                Button::new("wording-no")
                    .ghost()
                    .xsmall()
                    .label("Cancel")
                    .on_click(cx.listener(|this, _, window, cx| this.close_wording(window, cx))),
            )
            .child(
                Button::new("wording-yes")
                    .primary()
                    .xsmall()
                    .label("Reword")
                    .debug_selector(|| "wording-yes".into())
                    .on_click(cx.listener(|this, _, window, cx| this.reworded(window, cx))),
            );
        let wording = v_flex()
            .debug_selector(|| "wording".into())
            .flex_none()
            .gap_1()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(theme.border)
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.close_wording(window, cx)))
            .child(heading)
            .child(Textarea::new(input));
        Some(wording.into_any_element())
    }

    /// The commits being edited, when some are.
    pub(super) fn planning_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let planning = self.planning.as_ref()?;
        let theme = cx.theme();
        let (muted, danger, border) = (theme.muted_foreground, theme.danger, theme.border);
        let steps = &planning.plan.steps;
        let commits = crate::remotes::commits(steps.len());
        let what = match &planning.plan.branch {
            Some(branch) => {
                let branch = crate::truncate(branch, 40);
                format!("Rebase {commits} of {branch}, oldest first")
            }
            None => format!("Rebase {commits}, oldest first"),
        };
        let hint = match steps.iter().any(|step| step.pushed) {
            true => "Some are pushed: the branch then has to be pushed with force.",
            false => {
                "Drag a commit to move it. Click the word before it to reword, squash, fixup, or drop it."
            }
        };
        let problem = planning.plan.problem();
        let others = planning.plan.others();
        let others: Vec<String> = others.into_iter().map(|(name, _)| name).collect();
        let others = (!others.is_empty()).then(|| {
            let names = detente_core::unsent::listed(&others);
            let label = match others.len() {
                1 => format!("Move {} along", crate::truncate(&names, 30)),
                count => format!("Move {count} branches along"),
            };
            let tip = format!("{names}: at commits listed here. Left, they keep the old ones");
            div()
                .flex_none()
                .debug_selector(|| "move-branches".into())
                .child(
                    Checkbox::new("move-branches")
                        .label(label)
                        .xsmall()
                        .checked(planning.plan.moves_branches)
                        .disabled(planning.running)
                        .tooltip(tip)
                        .on_click(cx.listener(|this, _: &bool, _, cx| this.move_branches(cx))),
                )
        });
        let header = h_flex()
            .flex_none()
            .gap_3()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(border)
            .text_sm()
            .child(what)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(muted)
                    .child(hint),
            )
            .children(others)
            .child(
                Button::new("rebase-cancel")
                    .ghost()
                    .xsmall()
                    .label("Cancel")
                    .disabled(planning.running)
                    .debug_selector(|| "rebase-cancel".into())
                    .on_click(cx.listener(|this, _, window, cx| this.stop_planning(window, cx))),
            )
            .child(
                Button::new("rebase-start")
                    .primary()
                    .xsmall()
                    .label("Rebase")
                    .loading(planning.running)
                    .disabled(planning.running || problem.is_some())
                    .when_some(problem, |b, why| b.tooltip(why))
                    .debug_selector(|| "rebase-start".into())
                    .on_click(cx.listener(|this, _, _, cx| this.start_rebase(cx))),
            );
        let rows = uniform_list(
            "rebase",
            steps.len(),
            cx.processor(|this, range: Range<usize>, _, cx| {
                let Some(planning) = &this.planning else {
                    return Vec::new();
                };
                let steps = &planning.plan.steps;
                range
                    .filter_map(|at| Some(this.step_row(at, steps.get(at)?, cx)))
                    .collect()
            }),
        )
        .track_scroll(&planning.scroll)
        .flex_1()
        .min_h_0();
        // The keys are the list's alone: the box under it is typed in.
        let list = v_flex()
            .id("rebase-view")
            .debug_selector(|| "rebase-view".into())
            .track_focus(&self.focus)
            .key_context(match crate::settings::settings(cx).vim {
                true => concat!("Rebase", " ", "VimList"),
                false => REBASE_CONTEXT,
            })
            .flex_1()
            .min_h_0()
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.select_step(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.select_step(-1, cx)))
            .on_action(cx.listener(|this, _: &crate::vim::FileStart, _, cx| {
                this.select_step(isize::MIN, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::vim::FileEnd, _, cx| {
                    this.select_step(isize::MAX, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &MoveCommitDown, _, cx| this.move_step(1, cx)))
            .on_action(cx.listener(|this, _: &MoveCommitUp, _, cx| this.move_step(-1, cx)))
            .on_action(cx.listener(|this, _: &PickCommit, _, cx| this.set_action(Action::Pick, cx)))
            .on_action(
                cx.listener(|this, _: &SquashCommit, _, cx| this.set_action(Action::Squash, cx)),
            )
            .on_action(
                cx.listener(|this, _: &FixupCommit, _, cx| this.set_action(Action::Fixup, cx)),
            )
            .on_action(cx.listener(|this, _: &DropCommit, _, cx| this.set_action(Action::Drop, cx)))
            .on_action(cx.listener(|this, _: &MoveBranches, _, cx| this.move_branches(cx)))
            .on_action(cx.listener(|this, _: &RewordCommit, window, cx| this.reword(window, cx)))
            .on_action(cx.listener(|this, _: &StartRebase, _, cx| this.start_rebase(cx)))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| {
                if crate::chrome::on_button(&this.focus, window) {
                    return cx.propagate();
                }
                let planning = this.planning.as_ref();
                if let Some(step) = planning.and_then(|p| p.plan.steps.get(p.selected)) {
                    let rev = step.hash.clone();
                    let root = this.repo.root().to_path_buf();
                    window.dispatch_action(Box::new(crate::ShowCommitDiff { root, rev }), cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                // One key does not drop what was edited.
                match this.has_edited_plan(cx) {
                    true => this.edit(cx, |planning| {
                        planning.error = Some("click Cancel to drop these edits".into())
                    }),
                    false => this.stop_planning(window, cx),
                }
            }))
            .child(rows);
        let error = planning.error.clone().map(|error| {
            div()
                .flex_none()
                .px_3()
                .py_1()
                .text_sm()
                .text_color(danger)
                .child(crate::chrome::Said::new("rebase-error", error))
        });
        Some(
            v_flex()
                .size_full()
                .child(header)
                .children(error)
                .child(list)
                .children(self.wording_box(cx))
                .into_any_element(),
        )
    }
}
