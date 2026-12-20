//! The shown file's language server in the status bar, and restarting it (NAVIGA-8).

use std::path::Path;

use detente_core::lsp::State;
use gpui::component::ActiveTheme;
use gpui::component::native_menu::NativeMenu;
use gpui::component::tooltip::Tooltip;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, AppContext as _, Context, Focusable, InteractiveElement, IntoElement, MouseButton,
    ParentElement, StatefulInteractiveElement, Styled, div, px,
};

use super::CodeView;

impl CodeView {
    /// The program of the shown file's language server and where it is: none for a file with no
    /// server, or one not started.
    pub fn server_state(&self) -> Option<(&str, &State)> {
        (self.server.as_ref()).map(|(program, state)| (program.as_str(), state))
    }

    /// Reads where the shown file's server is, drawing again when that changed.
    pub(super) fn read_server_state(&mut self, cx: &mut Context<Self>) {
        let server = self.server_now(cx);
        if self.server != server {
            self.server = server;
            cx.notify();
        }
    }

    fn server_now(&self, cx: &Context<Self>) -> Option<(String, State)> {
        if self.rev.is_some() || self.unreadable.is_some() || self.outside().is_some() {
            return None;
        }
        let servers = crate::lsp::servers(cx)?;
        let path = self.shown.borrow();
        let program = servers.command(&path)?.into_iter().next()?;
        let program = (Path::new(&program).file_name())
            .map_or(program.clone(), |name| name.to_string_lossy().into_owned());
        match servers.state(self.repo.root(), &path) {
            State::None => None,
            state => Some((program, state)),
        }
    }

    /// Ends the shown file's language server, or forgets that it did not start, and starts
    /// another. One still starting is left to it.
    pub fn restart_server(&mut self, cx: &mut Context<Self>) {
        if self.rev.is_some() || self.unreadable.is_some() || self.outside().is_some() {
            return;
        }
        let Some(servers) = crate::lsp::servers(cx) else {
            return;
        };
        let path = self.shown.borrow().clone();
        if let Some(client) = servers.remove(self.repo.root(), &path) {
            // Dropping it asks it to shut down and waits.
            cx.background_spawn(async move { drop(client) }).detach();
        }
        self.lsp_synced = false;
        self.diagnostics_shown = None;
        crate::lsp::start(self.repo.root(), &path, cx);
        self.read_server_state(cx);
    }

    /// The server's program and state, small and muted, with a menu on click.
    pub(super) fn server_chip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (program, state) = self.server.as_ref()?;
        let theme = cx.theme();
        let (color, hover) = (theme.muted_foreground, theme.foreground);
        let (color, text) = match state {
            State::None => return None,
            State::Starting => (color, format!("{program} starting")),
            State::Busy(what) => (color, format!("{program}: {what}")),
            State::Ready => (color, program.clone()),
            State::Failed(_) => (theme.warning, format!("{program} failed")),
        };
        let error = match state {
            State::Failed(error) => Some(error.clone()),
            _ => None,
        };
        let chip = div()
            .id("language-server")
            .debug_selector(|| "language-server".into())
            .min_w_0()
            .max_w(px(280.))
            .truncate()
            .text_xs()
            .text_color(color)
            .cursor_pointer()
            .hover(|d| d.text_color(hover))
            .child(text)
            .when_some(error, |chip, error| {
                chip.tooltip(move |window, cx| Tooltip::new(error.clone()).build(window, cx))
            })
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
