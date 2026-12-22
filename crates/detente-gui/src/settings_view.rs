//! The settings tab (WORKSP-12): what the settings file chooses, as controls. It reads the
//! settings on each draw, and a change is written to the file, which stays the source.

mod fields;
mod servers;

use detente_core::settings::{
    Choice, DisplayChoice, Flag, Settings, Text, ThemeChoice, TokenSource,
};
use gpui::component::button::Button;
use gpui::component::switch::Switch;
use gpui::component::{ActiveTheme, Disableable, Selectable, Sizable, h_flex, v_flex};
use gpui::prelude::*;
use gpui::{Action, AnyElement, Context, ElementId, FocusHandle, SharedString, Window, div, px};

use crate::appearance::SetSetting;
use crate::settings::AppSettings;

pub struct SettingsView {
    pub(crate) focus: FocusHandle,
    fields: Vec<fields::Field>,
    adding: fields::Adding,
    servers: Vec<servers::Editing>,
}

/// How wide the names of the settings are, with the space after them.
const LABEL: f32 = 200.;

const TOKEN_SOURCES: [(TokenSource, &str); 4] = [
    (TokenSource::Auto, "Auto"),
    (TokenSource::Gh, "gh"),
    (TokenSource::Env, "Environment"),
    (TokenSource::Keychain, "Keychain"),
];

impl SettingsView {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        crate::account::ensure(cx);
        cx.observe_global_in::<AppSettings>(window, Self::sync)
            .detach();
        let adding = fields::Adding::new(window, cx);
        let mut view = SettingsView {
            focus: cx.focus_handle(),
            fields: Vec::new(),
            adding,
            servers: Vec::new(),
        };
        view.sync(window, cx);
        view
    }
}

/// `element` in a row of its own, named `id` for tests.
fn row(id: &'static str, element: impl IntoElement) -> AnyElement {
    h_flex()
        .child(div().debug_selector(|| id.to_owned()).child(element))
        .into_any_element()
}

/// A switch for `flag`, writing it to the file.
fn flag(settings: &Settings, flag: Flag, id: &'static str, label: &'static str) -> AnyElement {
    let switch = Switch::new(id)
        .label(label)
        .checked(flag.get(settings))
        .on_click(move |on, window, cx| {
            let choice = Choice::Flag(flag, *on);
            window.dispatch_action(Box::new(SetSetting { choice }), cx);
        });
    row(id, switch)
}

/// One of a row of buttons of which one is `chosen`.
fn source_button(id: impl Into<ElementId>, label: &'static str, chosen: bool) -> Button {
    (Button::new(id).small().outline())
        .label(label)
        .selected(chosen)
}

/// A row of `name` and the buttons `options`: each what it writes, its name for tests, its
/// label, and whether it is in effect.
fn options<const N: usize>(
    name: &'static str,
    options: [(Choice, String, &'static str, bool); N],
) -> AnyElement {
    let buttons = options.map(|(choice, id, label, chosen)| {
        source_button(SharedString::from(id.clone()), label, chosen)
            .debug_selector(move || id)
            .on_click(move |_, window, cx| {
                let choice = choice.clone();
                window.dispatch_action(Box::new(SetSetting { choice }), cx);
            })
    });
    h_flex()
        .gap_1()
        .child(div().w(px(LABEL - 4.)).child(name))
        .children(buttons)
        .into_any_element()
}

/// A row of `name`, what is chosen, and a button opening the list to choose from.
fn chosen(
    name: &'static str,
    value: String,
    id: &'static str,
    action: impl Action + Clone,
) -> AnyElement {
    h_flex()
        .gap_2()
        .child(div().w(px(LABEL - 8.)).child(name))
        .child(div().w(px(360.)).truncate().child(value))
        .child(
            Button::new(id)
                .small()
                .label("Change...")
                .on_click(move |_, window, cx| {
                    window.dispatch_action(Box::new(action.clone()), cx)
                }),
        )
        .into_any_element()
}

fn or_default(family: &str, default: &str) -> String {
    match family {
        "" => default.to_owned(),
        family => family.to_owned(),
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = cx.try_global::<AppSettings>();
        let path = state.and_then(|s| s.path.clone());
        let unread = state.and_then(|s| s.file_error().map(str::to_owned));
        let settings = crate::settings::settings(cx);
        let muted = cx.theme().muted_foreground;
        let note = move |text: SharedString| div().text_sm().text_color(muted).child(text);
        let section = |title: &'static str, rows: Vec<AnyElement>| {
            v_flex()
                .gap_2()
                .child(div().font_weight(gpui::FontWeight::BOLD).child(title))
                .children(rows)
        };
        let open_file = Button::new("settings-file")
            .small()
            .outline()
            .label("Open File")
            .disabled(path.is_none())
            .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::OpenSettings), cx));
        let header = h_flex()
            .gap_2()
            .child(note(match &path {
                Some(path) => path.display().to_string().into(),
                None => "There is no settings file.".into(),
            }))
            .child(open_file);
        let page = v_flex()
            .id("settings")
            .track_focus(&self.focus)
            .key_context("Settings")
            .debug_selector(|| "settings".into())
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .gap_4()
            .child(header);
        if let Some(error) = unread {
            let error = div().text_color(cx.theme().danger).child(error);
            return page.child(error).child(note(
                "Nothing can be changed here until the file is fixed.".into(),
            ));
        }

        let font = &settings.font;
        let theme = match settings.theme {
            ThemeChoice::System => "System",
            ThemeChoice::Light => "Light",
            ThemeChoice::Dark => "Dark",
        };
        let scheme = |name: &Option<String>| name.clone().unwrap_or_else(|| "default".to_owned());
        let schemes = format!(
            "{} (light), {} (dark)",
            scheme(&settings.colors.light.syntax_scheme),
            scheme(&settings.colors.dark.syntax_scheme)
        );
        let code_family = or_default(&font.code_family, "System monospace");
        let family = or_default(&font.family, "The code font");
        let appearance = vec![
            chosen("Theme", theme.into(), "settings-theme", crate::ChooseTheme),
            chosen(
                "Syntax colors",
                schemes,
                "settings-syntax",
                crate::ChooseSyntaxColors,
            ),
            chosen(
                "Code font",
                code_family,
                "settings-code-font",
                crate::ChooseCodeFont,
            ),
            chosen(
                "Code font size",
                font.code_size.to_string(),
                "settings-code-size",
                crate::ChooseCodeFontSize,
            ),
            chosen(
                "Window font",
                family,
                "settings-font",
                crate::ChooseWindowFont,
            ),
            chosen(
                "Window font size",
                font.size.to_string(),
                "settings-size",
                crate::ChooseWindowFontSize,
            ),
        ];
        let editing = vec![
            flag(&settings, Flag::Vim, "settings-vim", "Vim mode"),
            flag(
                &settings,
                Flag::RelativeLineNumbers,
                "settings-relative",
                "Relative line numbers",
            ),
            flag(
                &settings,
                Flag::RestoreTabs,
                "settings-restore",
                "Show a repository's tabs again when it is opened",
            ),
            self.text(
                Text::Leader,
                "Leader key",
                "What <leader> stands for in key bindings, e.g. space.",
                cx,
            ),
        ];
        let agents = vec![
            self.text(
                Text::AgentCommand,
                "Start Agent Here runs",
                "By your shell in the repository.",
                cx,
            ),
            self.text(
                Text::AgentTerminal,
                "In the terminal",
                "E.g. kitty, or iTerm on macOS. Empty: the system's.",
                cx,
            ),
            flag(
                &settings,
                Flag::Raise,
                "settings-raise",
                "Agents may bring a window forward",
            ),
            flag(
                &settings,
                Flag::FollowAgent,
                "settings-follow",
                "Follow an agent's moves while you use the window",
            ),
            flag(
                &settings,
                Flag::NotifyAgent,
                "settings-notify-agent",
                "Notify of an agent's questions, tours, and patches",
            ),
            flag(
                &settings,
                Flag::NotifyChecks,
                "settings-notify-checks",
                "Notify when a pull request's checks finish",
            ),
            flag(
                &settings,
                Flag::NotifyReviews,
                "settings-notify-reviews",
                "Notify when your review is asked for, and of replies and reviews",
            ),
        ];
        let diffs = vec![flag(
            &settings,
            Flag::SideBySide,
            "settings-side-by-side",
            "Open diffs side by side",
        )];
        let token = settings.github.token;
        let sources = TOKEN_SOURCES.map(|(source, label)| {
            let id = format!("settings-token-{source:?}").to_lowercase();
            (Choice::TokenSource(source), id, label, token == source)
        });
        let mut github: Vec<AnyElement> = crate::account::row(cx).into_iter().collect();
        github.extend([
            flag(
                &settings,
                Flag::ReadAhead,
                "settings-read-ahead",
                "Read the pull requests asking for your review before you open them",
            ),
            options("Token from", sources),
            self.text(
                Text::TokenEnv,
                "Environment variable",
                "What the token is read from, when it is from the environment.",
                cx,
            ),
        ]);
        github.extend(self.hosts(&settings, cx));
        let cloning = vec![
            self.text(
                Text::CloneDir,
                "Clones go in",
                "Each as OWNER/NAME in this folder.",
                cx,
            ),
            flag(
                &settings,
                Flag::CloneSsh,
                "settings-clone-ssh",
                "Try ssh before https",
            ),
        ];
        let mut tests = vec![self.text(
            Text::TestsCommand,
            "Run Tests runs",
            "By your shell at the repository's root. Empty: by its files, e.g. cargo test.",
            cx,
        )];
        tests.push(note("Repositories with a command of their own:".into()).into_any_element());
        tests.extend(self.repositories(cx));
        let phone = vec![self.text(
            Text::WebUrl,
            "Site",
            "Where Copy Phone Link leads. Empty: no phone links.",
            cx,
        )];
        let mut servers = vec![flag(
            &settings,
            Flag::LanguageServers,
            "settings-lsp",
            "Start language servers",
        )];
        servers.extend(self.servers(&settings, cx));
        servers.push(
            note(
                "The command of each language's server; empty starts none. A change is for \
                 servers started after it: Restart Language Server starts one again."
                    .into(),
            )
            .into_any_element(),
        );
        servers.extend(self.not_offered(&settings, cx));
        let updates = vec![flag(
            &settings,
            Flag::CheckForUpdates,
            "settings-update",
            "Look for a newer release once a day",
        )];
        let display = [
            (DisplayChoice::Auto, "Auto"),
            (DisplayChoice::Wayland, "Wayland"),
            (DisplayChoice::X11, "X11"),
        ]
        .map(|(display, label)| {
            let id = format!("settings-display-{display:?}").to_lowercase();
            let chosen = settings.display == display;
            (Choice::Display(display), id, label, chosen)
        });
        let mut starting: Vec<AnyElement> = Vec::new();
        if cfg!(target_os = "linux") {
            starting.push(options("Display server", display));
        }
        starting.push(self.text(
            Text::Socket,
            "Socket",
            "What commands and agents reach the app through, e.g. ~/.detente/detente.sock. \
             Empty: the default place.",
            cx,
        ));
        starting.push(note("Read when the app starts.".into()).into_any_element());
        let in_file =
            vec![note("Colors and key bindings are edited in the file.".into()).into_any_element()];
        page.child(section("Appearance", appearance))
            .child(section("Editing", editing))
            .child(section("Agents", agents))
            .child(section("Diffs", diffs))
            .child(section("GitHub", github))
            .child(section("Tests", tests))
            .child(section("Cloning", cloning))
            .child(section("Phone", phone))
            .child(section("Language servers", servers))
            .child(section("Updates", updates))
            .child(section("Starting", starting))
            .child(section("In the file", in_file))
    }
}
