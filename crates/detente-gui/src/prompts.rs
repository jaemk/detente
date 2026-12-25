//! The questions asked with `Window::prompt` (WORKSP-14) where the platform has no dialog of its
//! own (Linux): drawn in the window as the app's other panels are, and answered by keys too.

use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, Icon, Sizable, h_flex, v_flex};
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, PromptButton, PromptHandle, PromptLevel,
    PromptResponse, RenderablePromptHandle, SharedString, Window, div, prelude::*, px,
};

use crate::{Cancel, Confirm, SelectNext, SelectPrevious};

/// Draws the app's questions in its windows, in place of gpui's own drawing of them.
pub fn init(cx: &mut App) {
    cx.set_prompt_builder(ask);
}

fn ask(
    level: PromptLevel,
    message: &str,
    detail: Option<&str>,
    answers: &[PromptButton],
    handle: PromptHandle,
    window: &mut Window,
    cx: &mut App,
) -> RenderablePromptHandle {
    let question = cx.new(|cx| Question {
        warns: !matches!(level, PromptLevel::Info),
        message: message.to_owned().into(),
        detail: detail.map(|detail| detail.to_owned().into()),
        answers: answers.to_vec(),
        chosen: 0,
        focus: cx.focus_handle(),
    });
    handle.with_view(question, window, cx)
}

/// A question over a window, which takes nothing else until it is answered.
struct Question {
    warns: bool,
    message: SharedString,
    detail: Option<SharedString>,
    answers: Vec<PromptButton>,
    /// The answer enter gives, the first to begin with.
    chosen: usize,
    focus: FocusHandle,
}

impl Question {
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.answers.len().max(1) as isize;
        self.chosen = (self.chosen as isize + by).rem_euclid(count) as usize;
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        let cancels = self.answers.iter().position(PromptButton::is_cancel);
        // One that only says something is answered by its one button.
        if let Some(answer) = cancels.or((self.answers.len() == 1).then_some(0)) {
            cx.emit(PromptResponse(answer));
        }
    }
}

impl EventEmitter<PromptResponse> for Question {}

impl Focusable for Question {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Question {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, warning) = (theme.muted_foreground, theme.warning);
        let title = h_flex()
            .gap_2()
            .when(self.warns, |d| {
                let icon = Icon::from(IconName::TriangleAlert).small();
                d.child(icon.flex_none().text_color(warning))
            })
            .child(div().flex_1().min_w_0().child(self.message.clone()));
        let answers = self.answers.iter().enumerate().map(|(i, answer)| {
            Button::new(("answer", i))
                .debug_selector(move || format!("answer-{i}"))
                .small()
                .label(answer.label().clone())
                .map(|b| match i == self.chosen {
                    true => b.primary(),
                    false => b.outline(),
                })
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(PromptResponse(i))))
        });
        let detail = self.detail.clone();
        let body = v_flex()
            .gap_4()
            .p_4()
            .children(detail.map(|detail| div().text_sm().text_color(muted).child(detail)))
            .child(h_flex().flex_wrap().gap_2().children(answers));
        let panel = crate::chrome::panel("question", title, px(460.), &self.focus, cx)
            .key_context(concat!("Picker", " ", "Question"))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| this.cancel(cx)))
            .on_action(cx.listener(|this, _: &Confirm, _, cx| {
                cx.emit(PromptResponse(this.chosen));
            }))
            .child(body);
        // The window's own text, as this is drawn beside the view that sets it. gpui draws nothing
        // deferred in it, so it places the panel itself.
        v_flex()
            .size_full()
            .items_center()
            .pt(px(96.))
            .occlude()
            .bg(theme.overlay)
            .font_family(theme.font_family.clone())
            .text_size(theme.font_size)
            .child(panel)
    }
}
