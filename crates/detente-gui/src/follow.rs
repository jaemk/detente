//! Holding an agent's moves while the user is using the window (WORKSP-7).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use detente_core::command::Lines;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, Sizable, h_flex};
use gpui::{AnyElement, Context, Window, div, prelude::*};

use crate::workspace::Workspace;

/// How long after the user's last key or button press an agent's move is held.
pub const BUSY: Duration = Duration::from_secs(5);

/// Where an agent moved while its moves were held: a view, and the lines (and, in a diff,
/// the file) it went to there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub view: u64,
    pub lines: Option<Lines>,
    pub path: Option<PathBuf>,
}

impl Workspace {
    /// Notes a key or button press of the user's.
    pub fn touched(&mut self) {
        self.last_input = Some(Instant::now());
    }

    /// Whether the user pressed a key or button within [`BUSY`].
    pub fn busy(&self) -> bool {
        self.last_input.is_some_and(|at| at.elapsed() < BUSY)
    }

    /// Runs an agent's command that moves the focus or a view. With the `follow_agent`
    /// setting off and the user busy, the move is held: views open and update, but the focus,
    /// the shown tabs, and where views are stay, and [`Self::pending`] says where it went.
    /// [`Self::held`] says whether it was.
    pub fn moving<T>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) -> T,
    ) -> T {
        self.holding = !crate::settings::settings(cx).follow_agent && self.busy();
        self.held = self.holding;
        self.refocused = false;
        if !self.holding {
            self.pending = None;
            return run(self, window, cx);
        }
        self.resume(true, window, cx, run)
    }

    /// Runs a move read off the UI thread, held if it was when asked for (`holding`, see
    /// [`Self::moving`]).
    pub(crate) fn resume<T>(
        &mut self,
        holding: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) -> T,
    ) -> T {
        if !holding {
            return run(self, window, cx);
        }
        self.holding = true;
        // A view made or updated meanwhile may take the focus; it goes back.
        let focused = window.focused(cx);
        let ran = run(self, window, cx);
        self.holding = false;
        if let Some(focused) = focused.filter(|_| !std::mem::take(&mut self.refocused)) {
            window.focus(&focused, cx);
        }
        cx.notify();
        ran
    }

    /// Notes that the agent moved to view `view`, keeping where in it an earlier held move
    /// went.
    pub(crate) fn pend(&mut self, view: u64) {
        if self.pending.as_ref().map(|p| p.view) != Some(view) {
            self.pending = Some(Pending {
                view,
                lines: None,
                path: None,
            });
        }
    }

    /// Notes that the agent moved to `place`, a file of the diff in view `view`.
    pub(crate) fn pend_place(&mut self, view: u64, place: &detente_core::command::Place) {
        self.pending = Some(Pending {
            view,
            lines: place.lines,
            path: Some(place.path.clone()),
        });
    }

    /// Goes where the agent moved while its moves were held. Returns whether it had.
    pub fn go_to_pending(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let Some(pending) = self.pending.take() else {
            return Ok(false);
        };
        cx.notify();
        self.focus_view(Some(pending.view), None, window, cx)?;
        if pending.lines.is_some() || pending.path.is_some() {
            self.scroll(pending.view, pending.lines, pending.path, window, cx)?;
        }
        Ok(true)
    }

    /// The bar saying the agent moved somewhere the window did not follow, with buttons to go
    /// there and to dismiss it.
    pub(crate) fn pending_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pending = self.pending.as_ref()?;
        let tab = self.tabs().find(|t| t.id == pending.view)?;
        let mut place = tab.view.title(cx);
        if let Some(path) = &pending.path {
            place = format!("{place}, {}", path.display());
        }
        if let Some(lines) = pending.lines {
            place = match lines.end > lines.start {
                true => format!("{place}, lines {}-{}", lines.start, lines.end),
                false => format!("{place}, line {}", lines.start),
            };
        }
        let theme = cx.theme();
        Some(
            h_flex()
                .id("pending")
                .gap_2()
                .px_3()
                .py_1()
                .text_sm()
                .bg(theme.info.opacity(0.15))
                .border_b_1()
                .border_color(theme.border)
                .child(div().flex_1().child(format!("The agent moved to {place}")))
                .child(
                    Button::new("pending-go")
                        .ghost()
                        .xsmall()
                        .label("Go there")
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Err(error) = this.go_to_pending(window, cx) {
                                this.tell(error, cx);
                            }
                        })),
                )
                .child(
                    Button::new("pending-dismiss")
                        .ghost()
                        .xsmall()
                        .label("Dismiss")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pending = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }
}
