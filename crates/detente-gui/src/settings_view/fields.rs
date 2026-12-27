//! The texts of the settings tab: each is written to the file with enter, or once another place
//! has the focus.

use detente_core::lsp::{LANGUAGES, Language};
use detente_core::settings::{Choice, Color, Host, Settings, Text, TokenSource};
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::color_picker::ColorPickerState;
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, Keystroke, SharedString, Window, div};

use super::rows::{self, BOX, Row, over_about};
use super::{LABEL, SettingsView, TOKEN_SOURCES, wide};
use crate::appearance::SetSetting;

/// A text of the settings file that is typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum What {
    Text(Text),
    /// The command of a repository's tests, by its name.
    Tests(String),
    /// The page of another tracker's tickets, by what one starts with.
    Ticket(String),
    /// The environment variable of a GitHub Enterprise host's token, by the host's name.
    Variable(String),
    /// The command of a language's server.
    Server(&'static Language),
    /// A color of the dark theme, else of the light one.
    Color {
        dark: bool,
        color: Color,
    },
}

const TEXTS: [Text; 9] = [
    Text::Leader,
    Text::Editor,
    Text::AgentCommand,
    Text::AgentTerminal,
    Text::TestsCommand,
    Text::CloneDir,
    Text::WebUrl,
    Text::TokenEnv,
    Text::Socket,
];

impl What {
    /// All that `settings` has, the syntax colors with `syntax`.
    fn all(settings: &Settings, syntax: bool) -> Vec<What> {
        let repositories = settings.tests.repositories.keys().cloned();
        let tickets = settings.tickets.keys().cloned();
        let hosts = settings.github.hosts.keys().cloned();
        (TEXTS.into_iter().map(What::Text))
            .chain(repositories.map(What::Tests))
            .chain(tickets.map(What::Ticket))
            .chain(hosts.map(What::Variable))
            .chain(LANGUAGES.iter().map(What::Server))
            .chain(super::colors::all(syntax))
            .collect()
    }

    fn read(&self, settings: &Settings) -> String {
        match self {
            What::Text(text) => text.get(settings).to_owned(),
            What::Tests(name) => {
                (settings.tests.repositories.get(name).cloned()).unwrap_or_default()
            }
            What::Ticket(start) => settings.tickets.get(start).cloned().unwrap_or_default(),
            What::Variable(host) => (settings.github.hosts.get(host))
                .and_then(|host| host.token_env.clone())
                .unwrap_or_default(),
            What::Server(language) => match settings.lsp.servers.get(language.name) {
                Some(command) => words(command.iter().map(String::as_str)),
                None => What::default_of(language),
            },
            What::Color { dark, color } => {
                let colors = &settings.colors;
                let palette = if *dark { &colors.dark } else { &colors.light };
                palette.given(*color).unwrap_or_default().to_owned()
            }
        }
    }

    /// The command of `language`'s server when the settings have none.
    pub(super) fn default_of(language: &Language) -> String {
        words(language.command.iter().copied())
    }

    /// What writes `typed`.
    fn choice(&self, typed: String, settings: &Settings, cx: &App) -> Result<Choice, String> {
        Ok(match self {
            What::Text(Text::Leader) if !is_key(&typed, cx) => {
                return Err(format!("`{typed}` is not a key, as `space` or `ctrl-k` is"));
            }
            What::Text(text) => Choice::Text(*text, typed),
            What::Tests(name) => Choice::RepositoryTests(name.clone(), Some(typed)),
            What::Ticket(start) => Choice::Ticket(start.clone(), Some(typed)),
            What::Variable(name) => {
                let host = settings.github.hosts.get(name);
                let token = host.map_or(TokenSource::Auto, |host| host.token);
                let token_env = Some(typed).filter(|typed| !typed.is_empty());
                Choice::Host(name.clone(), Some(Host { token, token_env }))
            }
            What::Color { dark, color } => {
                let value = match typed.as_str() {
                    "" => None,
                    hex if hex.starts_with('#') => Some(typed),
                    hex => Some(format!("#{hex}")),
                };
                let (dark, color) = (*dark, *color);
                Choice::Color { dark, color, value }
            }
            What::Server(language) => {
                let command = shlex::split(&typed).ok_or("a quote or \\ in it is not finished")?;
                let own = command != language.command;
                Choice::Server(language.name.to_owned(), own.then_some(command))
            }
        })
    }

    /// Its name for tests.
    pub(super) fn id(&self) -> String {
        match self {
            What::Text(text) => format!("settings-{text:?}").to_lowercase(),
            What::Tests(name) => format!("settings-tests-{name}"),
            What::Ticket(start) => format!("settings-ticket-{start}"),
            What::Variable(host) => format!("settings-variable-{host}"),
            What::Server(language) => format!("settings-server-{}", language.name),
            What::Color { dark, color } => {
                let theme = if *dark { "dark" } else { "light" };
                let (Color::Theme(name) | Color::Syntax(name)) = color;
                format!("settings-{theme}-{name}")
            }
        }
    }
}

/// `command` as it is typed, its words quoted where they need to be.
fn words<'a>(command: impl Iterator<Item = &'a str> + Clone) -> String {
    // Only a nul cannot be quoted, and no program takes one.
    shlex::try_join(command.clone()).unwrap_or_else(|_| command.collect::<Vec<_>>().join(" "))
}

fn is_key(typed: &str, cx: &App) -> bool {
    let os = cx.platform_info().os;
    (typed.split_whitespace()).all(|key| Keystroke::parse_with_os(key, os).is_ok())
}

/// A [`What`] being typed.
pub(super) struct Field {
    pub(super) what: What,
    pub(super) input: Entity<InputState>,
    /// The file's text when the box was last given it.
    pub(super) known: String,
    /// Why what is typed was not written.
    pub(super) error: Option<String>,
    /// For a color.
    pub(super) picker: Option<Entity<ColorPickerState>>,
}

/// What is typed in `boxes`.
fn typed<const N: usize>(boxes: &[Entity<InputState>; N], cx: &App) -> [String; N] {
    (boxes.each_ref()).map(|input| input.read(cx).value().trim().to_owned())
}

/// The boxes of what is added, and why the last was not.
pub(super) struct Adding {
    repository: Entity<InputState>,
    command: Entity<InputState>,
    ticket: Entity<InputState>,
    page: Entity<InputState>,
    host: Entity<InputState>,
    refused: Option<(&'static str, String)>,
}

/// What enter in a box, or a button, does.
type Do = fn(&mut SettingsView, &mut Window, &mut Context<SettingsView>);

const TESTS: &str = "settings-add-tests";
const TICKETS: &str = "settings-add-tickets";
const HOST: &str = "settings-add-host";

impl Adding {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Adding {
        let mut input = |placeholder: &'static str, add: Do| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            cx.subscribe_in(&input, window, move |this, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    add(this, window, cx);
                }
            })
            .detach();
            input
        };
        Adding {
            repository: input("owner/name", SettingsView::add_tests),
            command: input("The command that runs its tests", SettingsView::add_tests),
            ticket: input("PROJ-", SettingsView::add_tickets),
            page: input(
                "https://example.atlassian.net/browse/PROJ-<num>",
                SettingsView::add_tickets,
            ),
            host: input("ghe.example.com", SettingsView::add_host),
            refused: None,
        }
    }
}

impl SettingsView {
    /// Gives each box the file's text when that changed, unless something was typed in it, and
    /// makes and drops those of entries added and taken out.
    pub(super) fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = crate::settings::settings(cx);
        let mut was = std::mem::take(&mut self.fields);
        for what in What::all(&settings, self.syntax) {
            let text = what.read(&settings);
            if let Some(at) = was.iter().position(|field| field.what == what) {
                let mut field = was.swap_remove(at);
                if field.known != text {
                    let input = field.input.read(cx);
                    let focus = gpui::Focusable::focus_handle(input, cx);
                    // Left as it was, going to another box would write it over the file's.
                    let typed = input.value().trim() != field.known.trim();
                    if !(typed && focus.is_focused(window)) {
                        field.error = None;
                        let text = text.clone();
                        (field.input).update(cx, |input, cx| input.set_value(text, window, cx));
                    }
                    field.known = text;
                }
                self.fields.push(field);
                continue;
            }
            let input = cx.new(|cx| InputState::new(window, cx).default_value(text.clone()));
            let of = what.clone();
            cx.subscribe_in(&input, window, move |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.save(&of, window, cx);
                }
            })
            .detach();
            self.fields.push(Field {
                what,
                input,
                known: text,
                error: None,
                picker: None,
            });
        }
        self.sync_colors(window, cx);
        self.sync_keys(cx);
        cx.notify();
    }

    pub(super) fn field(&mut self, what: &What) -> Option<&mut Field> {
        self.fields.iter_mut().find(|field| field.what == *what)
    }

    /// Writes what is typed for `what` when it is not what the file has.
    fn save(&mut self, what: &What, window: &mut Window, cx: &mut Context<Self>) {
        let settings = crate::settings::settings(cx);
        let Some(field) = self.field(what) else {
            return;
        };
        let typed = field.input.read(cx).value().trim().to_owned();
        if typed == what.read(&settings) {
            field.error = None;
            return cx.notify();
        }
        match what.choice(typed, &settings, cx) {
            Ok(choice) => self.choose_at(what, choice, window, cx),
            Err(error) => {
                field.error = Some(error);
                cx.notify();
            }
        }
    }

    /// Writes what is typed and not written yet, as going to another box does: the tab closes.
    pub(crate) fn write_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = |field: &&Field| field.input.read(cx).value().trim() != field.known.trim();
        let typed = self.fields.iter().filter(typed).map(|f| f.what.clone());
        for what in typed.collect::<Vec<What>>() {
            self.save(&what, window, cx);
        }
        self.write_servers(window, cx);
    }

    /// Whether something typed was refused, or is of a language server's settings and not saved.
    pub(crate) fn has_unwritten(&self, cx: &App) -> bool {
        let refused = |field: &Field| {
            field.error.is_some() && field.input.read(cx).value().trim() != field.known.trim()
        };
        self.fields.iter().any(refused) || self.edits_servers(cx)
    }

    /// Writes `choice` to the file.
    pub(super) fn make(
        choice: Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        crate::settings::choose(&choice, cx)?;
        if choice.is_of_token() {
            // The window reads again what it could not with the last token.
            window.dispatch_action(Box::new(SetSetting { choice }), cx);
        }
        Ok(())
    }

    /// Writes `choice`, said at `what`'s box when it cannot be.
    pub(super) fn choose_at(
        &mut self,
        what: &What,
        choice: Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let done = Self::make(choice, window, cx);
        if let Some(field) = self.field(what) {
            field.error = done.err();
        }
        cx.notify();
    }

    fn add_tests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let boxes = [self.adding.repository.clone(), self.adding.command.clone()];
        let [name, command] = typed(&boxes, cx);
        let known = crate::settings::settings(cx).tests.repositories;
        let done = match known.contains_key(&name) {
            true => Err(format!("{name} has a command already")),
            false => Self::make(Choice::RepositoryTests(name, Some(command)), window, cx),
        };
        self.added(TESTS, done, &boxes, window, cx);
    }

    fn add_tickets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let boxes = [self.adding.ticket.clone(), self.adding.page.clone()];
        let [start, page] = typed(&boxes, cx);
        let known = crate::settings::settings(cx).tickets;
        let done = match known.contains_key(&start) {
            true => Err(format!("{start} has a page already")),
            false => Self::make(Choice::Ticket(start, Some(page)), window, cx),
        };
        self.added(TICKETS, done, &boxes, window, cx);
    }

    fn add_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.adding.host.clone();
        let name = input.read(cx).value().trim().to_lowercase();
        let known = crate::settings::settings(cx).github.hosts;
        let done = match known.contains_key(&name) {
            true => Err(format!("{name} is there already")),
            false => Self::make(Choice::Host(name, Some(Host::default())), window, cx),
        };
        self.added(HOST, done, &[input], window, cx);
    }

    /// Empties `boxes` when what they said was added, else says why not.
    fn added(
        &mut self,
        to: &'static str,
        done: Result<(), String>,
        boxes: &[Entity<InputState>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if done.is_ok() {
            for input in boxes {
                input.update(cx, |input, cx| input.set_value("", window, cx));
            }
        }
        self.adding.refused = done.err().map(|why| (to, why));
        cx.notify();
    }

    /// `row` with `error` under it.
    pub(super) fn with_error(
        row: impl IntoElement,
        error: Option<&String>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let danger = cx.theme().danger;
        let error = error.map(|error| {
            div()
                .pl(wide(LABEL))
                .text_sm()
                .text_color(danger)
                .debug_selector(|| "settings-refused".into())
                .child(error.clone())
        });
        (v_flex().gap_1().child(row).children(error)).into_any_element()
    }

    /// `name`, as wide as those of the other settings.
    pub(super) fn label(name: impl Into<SharedString>) -> gpui::Div {
        div().w(wide(LABEL - 8.)).truncate().child(name.into())
    }

    /// `input`'s box, `width` wide, named `id` for tests.
    pub(super) fn boxed(
        input: &Entity<InputState>,
        id: String,
        width: f32,
    ) -> impl IntoElement + use<> {
        (div().w(wide(width)).debug_selector(move || id)).child(Input::new(input).small())
    }

    /// The button that puts `default` back in `field`, when it has something else.
    pub(super) fn reset(field: &Field, default: String, cx: &mut Context<Self>) -> Option<Button> {
        if field.known == default {
            return None;
        }
        let what = field.what.clone();
        let id = format!("{}-default", what.id());
        let selector = id.clone();
        let button = Button::new(SharedString::from(id))
            .ghost()
            .small()
            .label("Default")
            .debug_selector(move || selector)
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(input) = this.field(&what).map(|field| field.input.clone()) {
                    input.update(cx, |input, cx| input.set_value(default.clone(), window, cx));
                }
                this.save(&what, window, cx);
            }));
        Some(button)
    }

    /// The row of the setting `text`: `label`, its box, and what it is under it.
    pub(super) fn text(
        &self,
        text: Text,
        label: &'static str,
        about: &'static str,
        cx: &mut Context<Self>,
    ) -> Row {
        let what = What::Text(text);
        let words = format!("{label} {} {about}", text.name());
        let Some(field) = self.fields.iter().find(|field| field.what == what) else {
            return Row::new(&words, false, div());
        };
        let default = text.get(&Settings::default()).to_owned();
        let changed = field.known != default;
        let input = Self::boxed(&field.input, what.id(), BOX);
        let reset = Self::reset(field, default, cx);
        let row = h_flex()
            .gap_2()
            .child(rows::label(label, text.name()))
            .child(input)
            .children(reset);
        let row = over_about(row, about, cx);
        Row::new(
            &words,
            changed,
            Self::with_error(row, field.error.as_ref(), cx),
        )
    }

    /// The button that takes `what` out, which `choice` does.
    fn take_out(&self, what: &What, choice: Choice, cx: &mut Context<Self>) -> Button {
        let (id, what) = (format!("{}-remove", what.id()), what.clone());
        let selector = id.clone();
        Button::new(SharedString::from(id))
            .ghost()
            .small()
            .label("Remove")
            .debug_selector(move || selector)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.choose_at(&what, choice.clone(), window, cx);
            }))
    }

    /// `row`, which adds something, with its button and why what it said last was not added.
    fn adding(
        &self,
        id: &'static str,
        row: gpui::Div,
        add: Do,
        words: &str,
        cx: &mut Context<Self>,
    ) -> Row {
        let button = Button::new(id)
            .small()
            .outline()
            .label("Add")
            .debug_selector(move || id.into())
            .on_click(cx.listener(move |this, _, window, cx| add(this, window, cx)));
        let refused = self.adding.refused.as_ref().filter(|(to, _)| *to == id);
        let row = Self::with_error(row.gap_2().child(button), refused.map(|(_, why)| why), cx);
        Row::new(words, false, row)
    }

    /// The repositories with a test command of their own, and the boxes that add one.
    pub(super) fn repositories(&self, cx: &mut Context<Self>) -> Vec<Row> {
        let mut rows = Vec::new();
        for field in &self.fields {
            let What::Tests(name) = &field.what else {
                continue;
            };
            let remove = Choice::RepositoryTests(name.clone(), None);
            let words = format!("test command {name}");
            rows.push(self.named(field, name, remove, &words, cx));
        }
        let (repository, command) = (&self.adding.repository, &self.adding.command);
        let row = h_flex()
            .gap_2()
            .child(Self::boxed(
                repository,
                "settings-new-repository".into(),
                LABEL - 8.,
            ))
            .child(Self::boxed(command, "settings-new-command".into(), BOX));
        let words = "add a repository's test command tests.repositories";
        rows.push(self.adding(TESTS, row, Self::add_tests, words, cx));
        rows
    }

    /// The row of `field`, of the entry `name`, which `remove` takes out.
    fn named(
        &self,
        field: &Field,
        name: &str,
        remove: Choice,
        words: &str,
        cx: &mut Context<Self>,
    ) -> Row {
        let row = h_flex()
            .gap_2()
            .child(Self::label(name.to_owned()))
            .child(Self::boxed(&field.input, field.what.id(), BOX))
            .child(self.take_out(&field.what, remove, cx));
        let row = Self::with_error(row, field.error.as_ref(), cx);
        Row::new(words, true, row)
    }

    /// The tickets of other trackers that are links, and the boxes that add some.
    pub(super) fn tickets(&self, cx: &mut Context<Self>) -> Vec<Row> {
        let mut rows = Vec::new();
        for field in &self.fields {
            let What::Ticket(start) = &field.what else {
                continue;
            };
            let remove = Choice::Ticket(start.clone(), None);
            let words = format!("ticket links {start}");
            rows.push(self.named(field, start, remove, &words, cx));
        }
        let (ticket, page) = (&self.adding.ticket, &self.adding.page);
        let row = h_flex()
            .gap_2()
            .child(Self::boxed(
                ticket,
                "settings-new-ticket".into(),
                LABEL - 8.,
            ))
            .child(Self::boxed(page, "settings-new-page".into(), BOX));
        let words = "add ticket links to another tracker jira linear tickets";
        rows.push(self.adding(TICKETS, row, Self::add_tickets, words, cx));
        rows
    }

    /// The GitHub Enterprise hosts and where their tokens are from, and the box that adds one.
    pub(super) fn hosts(&self, settings: &Settings, cx: &mut Context<Self>) -> Vec<Row> {
        let mut rows = Vec::new();
        for field in &self.fields {
            let What::Variable(name) = &field.what else {
                continue;
            };
            let Some(host) = settings.github.hosts.get(name) else {
                continue;
            };
            let sources = TOKEN_SOURCES.map(|(source, label)| {
                let id = format!("settings-host-{name}-{source:?}").to_lowercase();
                let (selector, what) = (id.clone(), field.what.clone());
                let token_env = host.token_env.clone();
                let to = Host {
                    token: source,
                    token_env,
                };
                let choice = Choice::Host(name.clone(), Some(to));
                rows::source_button(SharedString::from(id), label, host.token == source)
                    .debug_selector(move || selector)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose_at(&what, choice.clone(), window, cx);
                    }))
            });
            let row = h_flex()
                .gap_2()
                .child(Self::label(name.clone()))
                .child(h_flex().gap_1().children(sources))
                .child("Variable")
                .child(Self::boxed(&field.input, field.what.id(), 200.))
                .child(self.take_out(&field.what, Choice::Host(name.clone(), None), cx));
            let row = Self::with_error(row, field.error.as_ref(), cx);
            rows.push(Row::new(
                &format!("enterprise host token {name}"),
                true,
                row,
            ));
        }
        let row = h_flex()
            .gap_2()
            .child(Self::label("Enterprise host"))
            .child(Self::boxed(
                &self.adding.host,
                "settings-new-host".into(),
                BOX,
            ));
        let words = "add an enterprise host github.hosts";
        rows.push(self.adding(HOST, row, Self::add_host, words, cx));
        rows
    }
}
