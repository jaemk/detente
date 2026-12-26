//! The shown file's language server in the status bar, and restarting it (NAVIGA-8).

use detente_core::lsp::State;
use gpui::component::ActiveTheme;
use gpui::component::native_menu::NativeMenu;
use gpui::component::tooltip::Tooltip;
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Focusable, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Stateful, StatefulInteractiveElement, Styled, div, px,
};

use super::CodeView;

/// `program`'s state, small and muted, with what is cut short, or why it does not run, in a
/// tooltip.
pub(crate) fn state_chip(program: &str, state: &State, cx: &App) -> Option<Stateful<Div>> {
    let theme = cx.theme();
    let color = theme.muted_foreground;
    let (color, text) = match state {
        State::None => return None,
        State::Starting => (color, format!("{program} starting")),
        State::Busy(what) => (color, format!("{program}: {what}")),
        State::Ready => (color, program.to_owned()),
        State::Troubled(trouble) => {
            let color = match trouble.error {
                true => theme.danger,
                false => theme.warning,
            };
            (color, format!("{program}: {}", trouble.line()))
        }
        State::Failed(_) => (theme.warning, format!("{program} failed")),
        State::Stopped(_) => (theme.warning, format!("{program} stopped")),
    };
    let whole = match state {
        State::Failed(why) | State::Stopped(why) if !why.is_empty() => why.clone(),
        State::Troubled(trouble) => trouble.message.clone(),
        _ => text.clone(),
    };
    let chip = div()
        .id("language-server")
        .debug_selector(|| "language-server".into())
        .min_w_0()
        .max_w(px(280.))
        .truncate()
        .text_xs()
        .text_color(color)
        .child(text)
        .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx));
    Some(crate::chrome::gives_way(chip, 10.))
}

impl CodeView {
    /// The program of the shown file's language server and where it is: none for a file with no
    /// server, or one not started.
    pub fn server_state(&self) -> Option<(&str, &State)> {
        (self.server.as_ref()).map(|(program, state)| (program.as_str(), state))
    }

    /// Reads where the shown file's server is, drawing again when that changed. Returns whether it
    /// did.
    pub(super) fn read_server_state(&mut self, cx: &mut Context<Self>) -> bool {
        let server = self.server_now(cx);
        let changed = self.server != server;
        if changed {
            self.server = server;
            cx.notify();
        }
        changed
    }

    /// The directory the language servers read the shown revision in: the work tree, or the
    /// hidden tree of a pull request's head ([`crate::hidden`]).
    pub(super) fn server_root(&self, cx: &App) -> Option<std::path::PathBuf> {
        crate::hidden::root(&self.repo, self.rev.as_deref(), cx)
    }

    fn server_now(&self, cx: &Context<Self>) -> Option<(String, State)> {
        if self.unreadable.is_some() || self.outside().is_some() {
            return None;
        }
        crate::lsp::state(&self.server_root(cx)?, &self.shown.borrow(), cx)
    }

    /// Ends the shown file's language server, or forgets that it stopped or did not start, and
    /// starts another. One still starting is left to it.
    pub fn restart_server(&mut self, cx: &mut Context<Self>) {
        if self.unreadable.is_some() || self.outside().is_some() {
            return;
        }
        let Some(root) = self.server_root(cx) else {
            return;
        };
        let Some(servers) = crate::lsp::servers(cx) else {
            return;
        };
        let path = self.shown.borrow().clone();
        if let Some(client) = servers.remove(&root, &path) {
            cx.background_spawn(async move { client.stop() }).detach();
        }
        self.lsp_synced = false;
        self.diagnostics_shown = None;
        crate::lsp::start(&root, &path, cx);
        self.read_server_state(cx);
    }

    /// The server's program and state, small and muted, with a menu on click.
    pub(super) fn server_chip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (program, state) = self.server.as_ref()?;
        let hover = cx.theme().foreground;
        let chip = state_chip(program, state, cx)?
            .cursor_pointer()
            .hover(|d| d.text_color(hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    // The menu's actions go to what has the focus.
                    let editor = this.editor.read(cx).focus_handle(cx);
                    window.focus(&editor, cx);
                    NativeMenu::new()
                        .menu("Restart", Box::new(crate::RestartLanguageServer))
                        .menu("Show Problems", Box::new(crate::Problems))
                        .show(event.position, window, cx);
                    cx.stop_propagation();
                }),
            );
        Some(chip.into_any_element())
    }
}
