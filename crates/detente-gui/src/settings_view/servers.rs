//! The language servers of the settings tab: each language's command, what its server is
//! configured with, and the programs that are not offered to be installed.

use detente_core::settings::{Choice, Settings, server_settings};
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::input::{InputEvent, Textarea, TextareaState};
use gpui::component::{ActiveTheme as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, SharedString, Window, div};

use super::fields::What;
use super::rows::{BOX, Row};
use super::{LABEL, SettingsView, wide};
use crate::settings::AppSettings;

/// What a language's server is configured with, being typed.
pub(super) struct Editing {
    language: &'static str,
    text: Entity<TextareaState>,
    /// The file's when it was opened.
    was: String,
    /// Why what is typed was not written.
    error: Option<String>,
}

impl Editing {
    fn edited(&self, cx: &App) -> bool {
        self.text.read(cx).value().trim() != self.was.trim()
    }
}

/// What the settings file configures `language`'s server with.
fn configured(language: &str, cx: &App) -> Result<String, String> {
    let path = (cx.try_global::<AppSettings>()).and_then(|settings| settings.path.clone());
    let Some(path) = path.filter(|path| path.exists()) else {
        return Ok(String::new());
    };
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    server_settings(&text, language)
}

/// A small button named `id`, also for tests.
fn button(id: String, label: &'static str) -> Button {
    let selector = id.clone();
    Button::new(SharedString::from(id))
        .small()
        .label(label)
        .debug_selector(move || selector)
}

impl SettingsView {
    /// Opens the box of what `language`'s server is configured with, or closes it.
    fn toggle_server(
        &mut self,
        language: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        if let Some(at) = self.servers.iter().position(|s| s.language == language) {
            self.servers.remove(at);
            return window.focus(&self.focus, cx);
        }
        let (was, error) = match configured(language, cx) {
            Ok(text) => (text, None),
            Err(error) => (String::new(), Some(error)),
        };
        let text = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .auto_grow(4, 16)
                .placeholder("In TOML, by the names its documentation uses");
            state.set_value(was.clone(), window, cx);
            state.focus(window, cx);
            state
        });
        cx.subscribe_in(&text, window, move |this, _, event, window, cx| {
            if let InputEvent::PressEnter {
                secondary: true, ..
            } = event
            {
                this.save_server(language, window, cx);
            }
        })
        .detach();
        self.servers.push(Editing {
            language,
            text,
            was,
            error,
        });
    }

    /// Writes what is typed for `language`'s server and closes its box.
    fn save_server(&mut self, language: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.servers.iter().position(|s| s.language == language) else {
            return;
        };
        let editing = &self.servers[at];
        let typed = editing.text.read(cx).value().to_string();
        let done = match configured(language, cx) {
            Ok(now) if now != editing.was => {
                Err("the file has other settings now: Cancel, and open them again".to_owned())
            }
            Ok(_) => {
                let choice = Choice::ServerSettings(language.to_owned(), typed);
                Self::make(choice, window, cx)
            }
            Err(error) => Err(error),
        };
        match done {
            Ok(()) => {
                self.servers.remove(at);
                window.focus(&self.focus, cx);
            }
            Err(error) => self.servers[at].error = Some(error),
        }
        cx.notify();
    }

    /// Writes what is typed for the servers, but what is not TOML.
    pub(super) fn write_servers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let edited = self.servers.iter().filter(|editing| editing.edited(cx));
        for language in edited.map(|s| s.language).collect::<Vec<_>>() {
            self.save_server(language, window, cx);
        }
    }

    /// Whether something is typed for a server and not written.
    pub(super) fn edits_servers(&self, cx: &App) -> bool {
        self.servers.iter().any(|editing| editing.edited(cx))
    }

    /// The box of what is typed in `editing`, with its buttons.
    fn server_box(editing: &Editing, cx: &mut Context<Self>) -> AnyElement {
        let language = editing.language;
        let id = format!("settings-server-{language}-text");
        let save = button(format!("settings-server-{language}-save"), "Save")
            .primary()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.save_server(language, window, cx);
            }));
        let cancel = button(format!("settings-server-{language}-cancel"), "Cancel")
            .ghost()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_server(language, window, cx);
            }));
        let mono = cx.theme().mono_font_family.clone();
        let text = div()
            .w(wide(560.))
            .debug_selector(move || id)
            .child(Textarea::new(&editing.text).font_family(mono));
        let buttons = h_flex()
            .gap_2()
            .child(save)
            .child(cancel)
            .child(crate::chrome::send_hint(cx));
        let typed = v_flex().pl(wide(LABEL)).gap_1().child(text).child(buttons);
        Self::with_error(typed, editing.error.as_ref(), cx)
    }

    /// The languages with servers: the command of each, and what it is configured with.
    pub(super) fn servers(&self, settings: &Settings, cx: &mut Context<Self>) -> Vec<Row> {
        let mut rows = Vec::new();
        for field in &self.fields {
            let What::Server(known) = &field.what else {
                continue;
            };
            let language = known.name;
            let editing = self.servers.iter().find(|s| s.language == language);
            // Marked when it has any.
            let label = match settings.lsp.settings.contains_key(language) {
                true => "Settings (set)...",
                false => "Settings...",
            };
            let open = button(format!("settings-server-{language}-settings"), label)
                .outline()
                .selected(editing.is_some())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.toggle_server(language, window, cx);
                }));
            let row = h_flex()
                .gap_2()
                .child(Self::label(language))
                .child(Self::boxed(&field.input, field.what.id(), BOX))
                .child(open)
                .children(Self::reset(field, What::default_of(known), cx));
            let row = v_flex()
                .gap_2()
                .child(Self::with_error(row, field.error.as_ref(), cx))
                .children(editing.map(|editing| Self::server_box(editing, cx)));
            let command = What::default_of(known);
            let words =
                format!("{language} {command} lsp.servers.{language} lsp.settings.{language}");
            let changed = field.known != command || settings.lsp.settings.contains_key(language);
            rows.push(Row::new(&words, changed, row));
        }
        rows
    }

    /// The programs that are not offered to be installed, each with a button that offers it
    /// again.
    pub(super) fn not_offered(&self, settings: &Settings, cx: &mut Context<Self>) -> Vec<Row> {
        let programs = settings.lsp.dont_ask.iter().map(|program| {
            let choice = Choice::AskAgain(program.clone());
            let again = button(format!("settings-ask-{program}"), "Offer Again")
                .outline()
                .on_click(cx.listener(move |_, _, window, cx| {
                    let choice = choice.clone();
                    let set = crate::appearance::SetSetting { choice };
                    window.dispatch_action(Box::new(set), cx);
                }));
            let row = h_flex()
                .gap_2()
                .child(super::rows::label("Not offered to install", "lsp.dont_ask"))
                .child(div().w(wide(BOX)).truncate().child(program.clone()))
                .child(again);
            let words = format!("not offered to install {program} lsp.dont_ask");
            Row::new(&words, true, row)
        });
        programs.collect()
    }
}
