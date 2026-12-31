//! The open pull requests the shown one is stacked with (REVIEW-1): named in its header, listed,
//! and stepped through.

use detente_core::github::{
    Client, Joining, Landed, MergeState, PullRequest, PullState, Repository, Reviewer, Reviews,
    Stack, Stacked,
};
use detente_core::recent::Section;
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, Disableable, Icon, Sizable, StyledExt, h_flex, v_flex};
use gpui::{AnyElement, Context, Div, EventEmitter, div, prelude::*, px};

use super::{DiffView, GitHub};
use crate::chrome::Answers as _;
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

/// The numbers of `pulls`, as `#1, #2 and #3`. `None` when there are none.
pub(super) fn numbers<'a>(pulls: impl Iterator<Item = &'a Stacked>) -> Option<String> {
    listed(pulls.map(|p| p.number))
}

/// `numbers`, as [`numbers`] gives them.
pub(super) fn listed(numbers: impl Iterator<Item = u64>) -> Option<String> {
    let mut numbers: Vec<String> = numbers.map(|n| format!("#{n}")).collect();
    let last = numbers.pop()?;
    Some(match numbers.is_empty() {
        true => last,
        false => format!("{} and {last}", numbers.join(", ")),
    })
}

/// A row of the stack's card: a pull request, or the branch they are all for.
struct Layer<'a> {
    number: u64,
    title: &'a str,
    state: PullState,
    draft: bool,
    additions: u64,
    deletions: u64,
    checks: Option<&'a str>,
    reviews: Reviews,
    /// What keeps it from merging that its other marks do not say.
    unfit: Option<&'static str>,
}

impl<'a> Layer<'a> {
    fn of(p: &'a Stacked) -> Layer<'a> {
        Layer {
            number: p.number,
            title: &p.title,
            state: p.state,
            draft: p.draft,
            additions: p.additions,
            deletions: p.deletions,
            checks: p.checks_state.as_deref(),
            reviews: p.reviews,
            unfit: match p.merge_state {
                Some(MergeState::Conflicts) => Some("conflicts"),
                Some(MergeState::Behind) => Some("behind"),
                _ => None,
            },
        }
    }

    /// Of the pull request shown.
    fn shown(pull: &'a PullRequest) -> Layer<'a> {
        let said =
            |what: fn(&Reviewer) -> bool| pull.reviewers.iter().filter(|r| what(r)).count() as u64;
        Layer {
            number: pull.number,
            title: &pull.title,
            state: pull.state,
            draft: pull.draft,
            additions: pull.additions,
            deletions: pull.deletions,
            checks: pull.checks_state.as_deref(),
            reviews: Reviews {
                approved: said(Reviewer::approves),
                changes_requested: said(Reviewer::against),
            },
            unfit: None,
        }
    }

    /// Where it stands, in words: nothing of what no one has to act on.
    fn says(&self) -> Vec<&'static str> {
        let state = match self.state {
            PullState::Merged => Some("merged"),
            PullState::Closed => Some("closed"),
            PullState::Open => self.draft.then_some("draft"),
        };
        let reviews = match self.reviews {
            reviews if reviews.changes_requested > 0 => Some("changes requested"),
            reviews => (reviews.approved > 0).then_some("approved"),
        };
        let checks = (self.checks)
            .map(detente_core::github::checks_text)
            .filter(|text| *text != "checks pass");
        // Once it is merged or closed the rest is past.
        let open = self.state == PullState::Open;
        let rest = [reviews, checks, self.unfit].into_iter().filter(|_| open);
        [state].into_iter().chain(rest).flatten().collect()
    }
}

/// The entries listing `stack`, the highest first, with `pull` among them.
fn entries(pull: &PullRequest, stack: &Stack) -> Vec<Entry> {
    let entry = |layer: Layer, base: &str| {
        let number = layer.number;
        let doc = std::iter::once(format!("into {base}"))
            .chain(layer.says().into_iter().map(str::to_owned));
        Entry::new(
            ShowStacked { number },
            format!("#{number} {}", layer.title),
            Some(doc.collect::<Vec<_>>().join(", ")),
        )
    };
    let stacked = |p: &Stacked| entry(Layer::of(p), &p.base_ref);
    let shown = entry(Layer::shown(pull), &pull.base_ref).in_use(true);
    (stack.above.iter().rev().map(stacked))
        .chain([shown])
        .chain(stack.below.iter().rev().map(stacked))
        .collect()
}

impl DiffView {
    /// Reads the stack of the pull request, off the UI thread. Until it is read the one read
    /// before stays; a read that fails is only logged, as nothing else waits for it.
    pub(super) fn read_stack(&mut self, cx: &mut Context<Self>) {
        let Some(pull) = self.pull.as_ref() else {
            return;
        };
        if pull.base_ref.is_empty() {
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
        let (at, all) = stack.at();
        let button = Button::new("stack")
            .debug_selector(|| "stack".into())
            .outline()
            .xsmall()
            .icon(IconName::Layers)
            .label(format!("{at} of {all}"))
            .tooltip(format!("{at} of {all} pull requests in a stack: list them"))
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus, cx);
                cx.emit(ListStack);
            }));
        Some(button)
    }

    /// The stack in the conversation: each pull request, the highest first, over the branch the
    /// lowest is opened into, with how they are linked on GitHub.
    pub(super) fn stack_card(&self, pull: &PullRequest, cx: &Context<Self>) -> Option<Div> {
        let stack = &self.pr.stack;
        if stack.is_empty() {
            return None;
        }
        let folded = crate::layout::folded(Section::Stack, cx);
        let (at, all) = stack.at();
        let place = match stack.place {
            Some(place) => format!("{at} of {all}, stack {} on GitHub", place.stack),
            None => format!("{at} of {all}"),
        };
        let muted = cx.theme().muted_foreground;
        let heading = h_flex()
            .gap_2()
            .child(super::fold_heading(Section::Stack, folded, cx))
            .child(div().flex_1().text_xs().text_color(muted).child(place));
        if folded {
            return Some(v_flex().child(heading));
        }
        let layers: Vec<Layer> = (stack.above.iter().rev().map(Layer::of))
            .chain([Layer::shown(pull)])
            .chain(stack.below.iter().rev().map(Layer::of))
            .collect();
        let rows: Vec<AnyElement> = (layers.iter().enumerate())
            .map(|(i, layer)| self.stack_row(layer, i == 0, layer.number == pull.number, cx))
            .collect();
        let base = (stack.below.first()).map_or(&pull.base_ref, |lowest| &lowest.base_ref);
        let ground = h_flex()
            .h(ROW)
            .px_1()
            .gap_2()
            .child(rail(IconName::GitBranch, muted, (true, false), cx))
            .child(
                div()
                    .debug_selector(|| "stack-base".into())
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(muted)
                    .child(match &stack.landed {
                        Some(landed) => {
                            let Landed { number, base_ref } = landed;
                            format!("{base}, merged into {base_ref} by #{number}")
                        }
                        None => base.clone(),
                    }),
            );
        Some(
            v_flex()
                .debug_selector(|| "stack-card".into())
                .child(heading.children(self.stack_links(pull, cx)))
                .children(rows)
                .child(ground),
        )
    }

    /// A pull request of the stack's card; a click shows it.
    fn stack_row(&self, layer: &Layer, top: bool, shown: bool, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let (hover, active, warning) = (theme.list_hover, theme.list_active, theme.warning);
        let (icon, color) = crate::chrome::pull_icon(layer.state, layer.draft, cx);
        let number = layer.number;
        let whole = format!("#{number} {}", layer.title);
        let done = layer.state != PullState::Open;
        h_flex()
            .id(("stacked", number as usize))
            .debug_selector(move || format!("stacked-{number}"))
            .h(ROW)
            .px_1()
            .gap_2()
            .rounded_md()
            .text_sm()
            .map(|d| match shown {
                true => d.bg(active),
                false => d
                    .cursor_pointer()
                    .hover(|d| d.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.show_stacked(number, cx))),
            })
            .tooltip(move |window, cx| {
                gpui::component::tooltip::Tooltip::new(whole.clone()).build(window, cx)
            })
            .child(rail(icon, color, (!top, true), cx))
            .child(
                div()
                    .flex_none()
                    .text_color(muted)
                    .child(format!("#{number}")),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .when(shown, |d| d.font_semibold())
                    .when(done, |d| d.text_color(muted))
                    .child(crate::chrome::title_line(layer.title, cx)),
            )
            .children(layer.unfit.map(|word| crate::chrome::chip(word, warning)))
            .when(layer.draft, |d| {
                d.child(crate::chrome::chip("draft", muted))
            })
            .child(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .text_xs()
                    .children(crate::chrome::review_counts(layer.reviews, cx))
                    .children(crate::chrome::checks_mark(layer.checks, cx))
                    .child(crate::chrome::line_counts(
                        layer.additions,
                        layer.deletions,
                        cx,
                    )),
            )
            .into_any_element()
    }

    /// The buttons that link the stack on GitHub and take it apart there.
    fn stack_links(&self, pull: &PullRequest, cx: &Context<Self>) -> Vec<AnyElement> {
        let stack = &self.pr.stack;
        let acting = self.pr.acting.is_some();
        let mut buttons = Vec::new();
        if let Some(joining) = stack.joining(pull).filter(|_| pull.can_edit) {
            let (label, tip) = match &joining {
                Joining::New(pulls) => (
                    "Link on GitHub".to_owned(),
                    format!(
                        "Make these {} pull requests a stack there, to merge together",
                        pulls.len()
                    ),
                ),
                Joining::Add { stack, pulls } => (
                    format!("Add {} to stack {stack}", pulls.len()),
                    "Link the ones on top with the rest on GitHub".to_owned(),
                ),
            };
            let button = Button::new("link-stack")
                .debug_selector(|| "link-stack".into())
                .xsmall()
                .icon(IconName::Layers)
                .label(label)
                .tooltip(tip)
                .loading(self.pending("link-stack"))
                .disabled(acting)
                .on_click(cx.listener(|this, _, _, cx| {
                    let result = this.link_stack(cx);
                    this.pressed("link-stack", result, cx);
                }));
            buttons.push(button.into_any_element());
        }
        let Some(place) = stack.place.filter(|_| pull.can_edit) else {
            return buttons;
        };
        if !self.pr.unstacking {
            let ask = Button::new("unstack")
                .debug_selector(|| "unstack".into())
                .ghost()
                .xsmall()
                .label("Unlink")
                .tooltip(format!(
                    "Take the pull requests not merged yet out of stack {}: they stay open",
                    place.stack
                ))
                .disabled(acting)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.pr.unstacking = true;
                    cx.notify();
                }));
            buttons.push(ask.into_any_element());
            return buttons;
        }
        let confirm = Button::new("confirm-unstack")
            .debug_selector(|| "confirm-unstack".into())
            .danger()
            .xsmall()
            .label("Confirm: unlink")
            .loading(self.pending("confirm-unstack"))
            .disabled(acting)
            .on_answer(cx.listener(|this, _, _, cx| {
                let result = this.unstack(cx);
                this.pressed("confirm-unstack", result, cx);
            }));
        let keep = Button::new("keep-stack")
            .ghost()
            .xsmall()
            .label("Not yet")
            .on_click(cx.listener(|this, _, _, cx| {
                this.pr.unstacking = false;
                cx.notify();
            }));
        buttons.extend([confirm.into_any_element(), keep.into_any_element()]);
        buttons
    }

    /// Links the stack's pull requests on GitHub, so that they merge together.
    pub fn link_stack(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        let joining = (self.pr.stack.joining(pull)).ok_or("there is nothing to link")?;
        self.write_stack("linked as a stack", cx, move |client, repository| {
            client.link_stack(repository, &joining)
        })
    }

    /// Takes the pull requests not merged yet out of the stack on GitHub.
    pub fn unstack(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let place = self.pr.stack.place.ok_or("it is in no stack on GitHub")?;
        self.write_stack("taken out of their stack", cx, move |client, repository| {
            client.unstack(repository, place.stack)
        })
    }

    /// Has GitHub do `write` to the stack, off the UI thread, then reads it again: the pull
    /// requests were `done`.
    fn write_stack(
        &mut self,
        done: &'static str,
        cx: &mut Context<Self>,
        write: impl FnOnce(&mut Client, &Repository) -> Result<(), String> + Send + 'static,
    ) -> Result<(), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        let repository = pull.repository.clone();
        let changing = self.begin("Changing the stack on GitHub...", cx)?;
        let (connect, writing) = super::writer(&self.pr.writes, self.host(), cx);
        let sent = crate::busy::change(changing, cx, async move {
            write(&mut connect.client()?, &repository)
        });
        cx.spawn(async move |this, cx| {
            let result = sent.await;
            drop(writing);
            let _ = this.update(cx, |this, cx| {
                this.pr.acting = None;
                this.pr.unstacking = false;
                match result {
                    Ok(()) => {
                        this.read_stack(cx);
                        this.say_done(format!("the pull requests were {done}"), cx);
                    }
                    Err(error) => {
                        let may = "the stack may have been changed";
                        this.say_failed("change the stack", may, &error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// What merging the pull request takes, and into which branch: its commits into its base. One
    /// in a stack on GitHub is merged with those below it, into the branch the lowest is for.
    pub(super) fn merged_what(&self) -> (String, String) {
        let stack = &self.pr.stack;
        let own = self.pull.as_ref();
        if let (Some(lowest), Some(pull)) = (stack.merges_with().next(), own) {
            let below = stack.merges_with().map(|p| p.number);
            let named = listed(below.chain([pull.number])).unwrap_or_default();
            return (named, lowest.base_ref.clone());
        }
        let commits = super::actions::commits_or_it(self.commit_count());
        (commits, own.map_or(String::new(), |p| p.base_ref.clone()))
    }

    /// What merging the pull request does to those below it, and which of them stand in its way.
    pub(super) fn stack_note(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let stack = &self.pr.stack;
        let below = stack.merges_with().count();
        // What is held against them, each with those it is held against.
        let mut held: Vec<(&str, Vec<&Stacked>)> = Vec::new();
        for pull in stack.merges_with() {
            let Some(why) = pull.blocked() else {
                continue;
            };
            match held.iter_mut().find(|(said, _)| *said == why) {
                Some((_, pulls)) => pulls.push(pull),
                None => held.push((why, vec![pull])),
            }
        }
        let text = match (numbers(stack.merges_with()), stack.below.last()) {
            (Some(named), _) => {
                let with = match below > 3 {
                    true => format!("the {below}"),
                    false => named,
                };
                let held: Vec<String> = (held.iter())
                    .map(|(why, pulls)| {
                        let numbers = numbers(pulls.iter().copied()).unwrap_or_default();
                        format!("{why} ({numbers})")
                    })
                    .collect();
                let held = match held.is_empty() {
                    true => String::new(),
                    false => format!(" In the way: {}.", held.join(", ")),
                };
                format!("It merges with {with} below it.{held}")
            }
            // Merged into the branch of one still open, it is not in the base of that one.
            (None, Some(under)) if under.state == PullState::Open => format!(
                "It is opened into {}, the branch of #{}: merged first, it goes in there, not into {}.",
                under.head_ref,
                under.number,
                stack.below.first().map_or("", |lowest| &lowest.base_ref),
            ),
            _ => match (&stack.landed, &self.pull) {
                (Some(landed), Some(pull)) => format!(
                    "#{} merged {} into {}. Merged here, it goes into {}, not into {}.",
                    landed.number, pull.base_ref, landed.base_ref, pull.base_ref, landed.base_ref
                ),
                _ => return None,
            },
        };
        let theme = cx.theme();
        let color = match held.is_empty() && stack.landed.is_none() {
            true => theme.muted_foreground,
            false => theme.warning,
        };
        Some(
            h_flex()
                .debug_selector(|| "stack-note".into())
                .items_start()
                .gap_1()
                .text_sm()
                .text_color(color)
                // As tall as a line of the text.
                .child(h_flex().h_5().child(Icon::from(IconName::Layers).xsmall()))
                .child(div().flex_1().min_w_0().child(text)),
        )
    }
}

/// The height of a row of the stack's card.
const ROW: gpui::Pixels = px(28.);

/// The icon of a row of the stack's card, on the line that joins it to the row over and the row
/// under it, when `joined` to them.
fn rail(
    icon: IconName,
    color: gpui::Hsla,
    joined: (bool, bool),
    cx: &gpui::App,
) -> impl IntoElement + use<> {
    let border = cx.theme().border;
    let line = move |drawn: bool| div().flex_1().w(px(1.)).when(drawn, |d| d.bg(border));
    v_flex()
        .flex_none()
        .h_full()
        .items_center()
        .child(line(joined.0))
        .child(Icon::from(icon).small().text_color(color))
        .child(line(joined.1))
}
