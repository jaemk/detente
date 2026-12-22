//! The open pull requests the shown one is stacked with (REVIEW-1): named in its header, listed,
//! and stepped through.

use detente_core::github::{PullRequest, PullState, Stack, Stacked};
use gpui::assets::IconName;
use gpui::component::Sizable;
use gpui::component::button::{Button, ButtonVariants};
use gpui::{AppContext as _, Context, EventEmitter, InteractiveElement, IntoElement};

use super::{DiffView, GitHub};
use crate::palette::Entry;

/// Shows pull request `number` of the shown one's stack.
#[derive(Debug, Clone, PartialEq, Eq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct ShowStacked {
    pub number: u64,
}

/// Asks the window to show this pull request of the view's repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenStacked(pub Stacked);

impl EventEmitter<OpenStacked> for DiffView {}

/// Asks the window to list the stack of the view's pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListStack;

impl EventEmitter<ListStack> for DiffView {}

/// The entries listing `stack`, the highest first, with `pull` among them.
fn entries(pull: &PullRequest, stack: &Stack) -> Vec<Entry> {
    let entry = |number: u64, title: &str, base: &str| {
        Entry::new(
            ShowStacked { number },
            format!("#{number} {title}"),
            Some(format!("into {base}")),
        )
    };
    let stacked = |p: &Stacked| entry(p.number, &p.title, &p.base_ref);
    let mut shown = entry(pull.number, &pull.title, &pull.base_ref);
    shown.keys = Some("in use".into());
    (stack.above.iter().rev().map(stacked))
        .chain([shown])
        .chain(stack.below.iter().rev().map(stacked))
        .collect()
}

impl DiffView {
    /// Reads the stack of an open pull request, off the UI thread. Until it is read the one read
    /// before stays; a read that fails is only logged, as nothing else waits for it.
    pub(super) fn read_stack(&mut self, cx: &mut Context<Self>) {
        let Some(pull) = self.pull.as_ref() else {
            return;
        };
        if pull.state != PullState::Open || pull.base_ref.is_empty() {
            self.pr.stack = Stack::default();
            return;
        }
        let github = cx.default_global::<GitHub>().clone();
        let (pull, host) = (pull.clone(), self.host());
        let (number, head) = (pull.number, pull.head_ref.clone());
        let reading = cx.background_spawn(async move { github.0(&host)?.stack(&pull) });
        cx.spawn(async move |this, cx| {
            let stack = match reading.await {
                Ok(stack) => stack,
                Err(error) => return log::info!("the stack of #{number}: {error}"),
            };
            let _ = this.update(cx, |this, cx| {
                let still = |p: &PullRequest| p.head_ref == head;
                if this.pull.as_ref().is_some_and(still) && this.pr.stack != stack {
                    this.pr.stack = stack;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The entries listing the stack.
    pub(crate) fn stack_entries(&self) -> Vec<Entry> {
        let pull = self.pull.as_ref();
        pull.map_or(Vec::new(), |pull| entries(pull, &self.pr.stack))
    }

    /// Shows the pull request `by` steps up its stack (-1: the one it stands on).
    pub fn step_stack(&mut self, by: isize, cx: &mut Context<Self>) {
        let next = match by < 0 {
            true => self.pr.stack.below.last(),
            false => self.pr.stack.above.first(),
        };
        match next.cloned() {
            Some(next) => cx.emit(OpenStacked(next)),
            None if by < 0 => self.say_done("not opened into another pull request's branch", cx),
            None => self.say_done("no pull request is opened into this branch", cx),
        }
    }

    pub(super) fn show_stacked(&mut self, number: u64, cx: &mut Context<Self>) {
        let stack = &self.pr.stack;
        let of = stack.below.iter().chain(&stack.above);
        if let Some(pull) = of.into_iter().find(|p| p.number == number).cloned() {
            cx.emit(OpenStacked(pull));
        }
    }

    /// The place of the pull request in its stack, which lists it.
    pub(super) fn stack_button(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let stack = &self.pr.stack;
        if stack.is_empty() {
            return None;
        }
        let at = stack.below.len() + 1;
        let all = at + stack.above.len();
        let button = Button::new("stack")
            .debug_selector(|| "stack".into())
            .ghost()
            .xsmall()
            .icon(IconName::Layers)
            .label(format!("{at} of {all}"))
            .tooltip(format!(
                "{at} of {all} open pull requests in a stack: list them"
            ))
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus, cx);
                cx.emit(ListStack);
            }));
        Some(button)
    }
}
