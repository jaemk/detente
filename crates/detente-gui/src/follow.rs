//! Holding an agent's moves while the user is using the window (WORKSP-7).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use detente_core::command::Lines;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, Sizable, h_flex};
use gpui::{AnyElement, App, Context, FocusHandle, Focusable, Window, div, prelude::*};

use crate::workspace::{View, Workspace};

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

    /// Notes a key press of the user's, which wrote a character when `wrote`.
    pub fn pressed(&mut self, wrote: bool) {
        self.touched();
        if wrote {
            self.last_typed = self.last_input;
        }
    }

    /// Notes that the box the user wrote in is gone: what they typed there was not for what has the
    /// focus now.
    pub(crate) fn left_box(&mut self) {
        self.last_typed = None;
    }

    /// Whether the user is writing: a text box or an editor has the focus, and they typed text
    /// within [`BUSY`].
    pub(crate) fn writing(&self, window: &Window) -> bool {
        (self.last_typed).is_some_and(|at| at.elapsed() < BUSY) && crate::chrome::in_text(window)
    }

    /// The text boxes of the side panel, which stay where they are as tabs change.
    fn panel_boxes(&self, cx: &App) -> Vec<FocusHandle> {
        let boxes = (self
            .questions
            .iter()
            .filter_map(|asked| asked.text.as_ref()))
        .chain(self.tours.iter().map(|tour| &tour.comment))
        .chain(self.proposals.iter().filter_map(|p| p.editor.as_ref()))
        .chain(self.patches_withdrawn.iter().map(|w| &w.text))
        .chain(&self.finding_comment)
        .chain(self.composing.as_ref().map(|composing| &composing.note));
        let reasons = self.proposals.iter().filter_map(|p| p.rejecting.as_ref());
        (boxes.map(|text| text.focus_handle(cx)))
            .chain(reasons.map(|text| text.focus_handle(cx)))
            .collect()
    }

    /// The one of them that has the focus.
    fn panel_box(&self, window: &Window, cx: &App) -> Option<FocusHandle> {
        let focused = window.focused(cx)?;
        self.panel_boxes(cx).contains(&focused).then_some(focused)
    }

    /// Whether a text box of the side panel has the keys, of any of its sections, in the window the
    /// user is in, or typed in within [`BUSY`].
    pub(crate) fn writes_beside(&self, window: &Window, cx: &App) -> bool {
        let of_panel = || {
            let mut shown =
                (self.panes().into_iter()).filter_map(|pane| pane.tabs.get(pane.active));
            let in_view = shown.any(|tab| tab.view.focus_handle(cx).contains_focused(window, cx));
            let tree = self.tree.focus.as_ref();
            !in_view && !tree.is_some_and(|tree| tree.contains_focused(window, cx))
        };
        crate::chrome::in_text(window)
            && self.palette.is_none()
            && (window.is_window_active() || self.writing(window))
            && of_panel()
    }

    /// Runs `show`, which may move the focus to what it shows, and gives the focus back to the
    /// side panel's box when that had it: what is typed next is still meant for it. For an
    /// agent's move (`of_agent`) only while the user writes there.
    pub(crate) fn keep_box<T>(
        &mut self,
        of_agent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        show: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) -> T,
    ) -> T {
        let written_in = (self.panel_box(window, cx)).filter(|_| !of_agent || self.writing(window));
        let shown = show(self, window, cx);
        if let Some(written_in) = written_in.filter(|own| self.panel_boxes(cx).contains(own)) {
            window.focus(&written_in, cx);
        }
        shown
    }

    /// Whether the user pressed a key or button within [`BUSY`].
    pub fn busy(&self) -> bool {
        self.last_input.is_some_and(|at| at.elapsed() < BUSY)
    }

    /// Runs a command that moves the focus or a view. While the user writes in a view and an
    /// agent's session sent it (`by_agent`), or is busy with the `follow_agent` setting off, the
    /// move is held: views open and update, but the focus, the shown tabs, and where views are
    /// stay, and [`Self::pending`] says where it went. [`Self::held`] says whether it was.
    pub fn moving<T>(
        &mut self,
        by_agent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) -> T,
    ) -> T {
        let writes_in_view =
            by_agent && self.writing(window) && self.panel_box(window, cx).is_none();
        let follows = crate::settings::settings(cx).follow_agent;
        self.holding = writes_in_view || !follows && self.busy();
        self.held = self.holding;
        self.refocused = false;
        if !self.holding {
            self.pending = None;
            self.of_agent = true;
            let ran = self.keep_box(true, window, cx, run);
            self.of_agent = false;
            return ran;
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

    /// Notes that the agent moved to `lines` of `path`, a file of the diff in view `view`.
    pub(crate) fn pend_place(&mut self, view: u64, path: &Path, lines: Option<Lines>) {
        self.pending = Some(Pending {
            view,
            lines,
            path: Some(path.to_path_buf()),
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

    /// Where [`Self::pending`] is, for the user to read: a file and its lines, and what else the
    /// view shows, e.g. `src/a.rs, line 3 (main..work tree)`.
    pub fn pending_place(&self, cx: &App) -> Option<String> {
        let pending = self.pending.as_ref()?;
        let tab = self.tabs().find(|t| t.id == pending.view)?;
        let title = tab.view.title(cx);
        let title = title.strip_prefix("detente: ").unwrap_or(&title);
        let lines = match pending.lines {
            Some(lines) if lines.end > lines.start => {
                format!(", lines {}-{}", lines.start, lines.end)
            }
            Some(lines) => format!(", line {}", lines.start),
            None => String::new(),
        };
        let info = self.info(tab, cx);
        Some(match (&tab.view, &pending.path) {
            (View::Code(_), _) => match info.rev {
                Some(rev) => format!(
                    "{}{lines} ({})",
                    info.path.display(),
                    crate::short_rev(&rev)
                ),
                None => format!("{}{lines}", info.path.display()),
            },
            (_, Some(path)) => {
                let path = path.strip_prefix(&info.repo).unwrap_or(path);
                format!("{}{lines} ({title})", path.display())
            }
            (_, None) => format!("{title}{lines}"),
        })
    }

    /// The bar saying the agent moved somewhere the window did not follow, with buttons to go
    /// there and to dismiss it.
    pub(crate) fn pending_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let place = self.pending_place(cx)?;
        let theme = cx.theme();
        Some(
            h_flex()
                .id("pending")
                .gap_2()
                .px_3()
                .py_1()
                .text_sm()
                .bg(crate::chrome::tint(theme.info, 0.15))
                .child(div().min_w_0().child(format!("The agent moved to {place}")))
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
