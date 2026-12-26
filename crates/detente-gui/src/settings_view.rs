//! The settings tab (WORKSP-12): what the settings file chooses, as controls. It reads the
//! settings on each draw, and a change is written to the file, which stays the source.

mod colors;
mod fields;
mod keys;
mod rows;
mod servers;

use detente_core::settings::{
    Choice, DisplayChoice, Flag, Font, LinksTo, Settings, Text, ThemeChoice, TokenSource,
};
use gpui::component::button::Button;
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::component::{
    ActiveTheme, Disableable, Icon, IconName, Selectable, Sizable, h_flex, v_flex,
};
use gpui::prelude::*;
use gpui::{
    Context, Entity, FocusHandle, Focusable as _, Rems, ScrollHandle, SharedString, Window, div,
    rems,
};

use crate::settings::AppSettings;
use rows::{Named, Row, chosen, flag, named, options};

pub struct SettingsView {
    pub(crate) focus: FocusHandle,
    fields: Vec<fields::Field>,
    adding: fields::Adding,
    servers: Vec<servers::Editing>,
    /// Whether the syntax colors are shown.
    syntax: bool,
    picked: Option<colors::Picked>,
    /// What is typed to find settings by.
    find: Entity<InputState>,
    /// Whether only what the file changes is shown.
    changed_only: bool,
    /// Whether the view was last drawn narrower than [`NARROW`].
    narrow: bool,
    scroll: ScrollHandle,
    /// The section to be scrolled to once it is drawn.
    go_to: Option<&'static str>,
    /// The section last gone to, until the view is scrolled.
    at: Option<&'static str>,
    keys: keys::Keys,
}

/// The section of the account, the token, and the hosts.
pub(crate) const GITHUB: &str = "GitHub";

/// A width of `pixels` with text of the default size, and wider as the text is larger.
fn wide(pixels: f32) -> Rems {
    rems(pixels / 13.)
}

/// How wide the names of the settings are, with the space after them.
const LABEL: f32 = 200.;

/// How wide the list of the sections is.
const SECTIONS: f32 = 150.;

/// A view narrower than this leaves out the list of sections.
const NARROW: f32 = 700.;

/// The least width the settings are laid out in: a narrower view scrolls sideways.
const LEAST: f32 = 520.;

const TOKEN_SOURCES: [(TokenSource, &str); 4] = [
    (TokenSource::Auto, "Auto"),
    (TokenSource::Gh, "gh"),
    (TokenSource::Env, "Environment"),
    (TokenSource::Keychain, "Keychain"),
];

/// Shows the settings that have the words of `text`, which the palette was given.
#[derive(Debug, Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct FindSettings {
    pub text: String,
}

/// The palette's entry for `text`, when no command is named so.
pub(crate) fn find_entry(text: &str) -> Option<crate::palette::Entry> {
    let text = text.trim().to_owned();
    (text.chars().count() >= 3).then(|| {
        let title = format!("Find \"{text}\" in Settings");
        crate::palette::Entry::new(FindSettings { text }, title, None)
    })
}

impl SettingsView {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        crate::account::ensure(cx);
        cx.observe_global_in::<AppSettings>(window, Self::sync)
            .detach();
        // Back from GitHub, where the app's permissions are accepted.
        cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                crate::account::recheck(cx);
            }
        })
        .detach();
        let adding = fields::Adding::new(window, cx);
        let keys = keys::Keys::new(window, cx);
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Find a setting"));
        cx.subscribe(&find, |this, _, event, cx| {
            if let InputEvent::Change = event {
                this.scroll.set_offset(Default::default());
                this.at = None;
                cx.notify();
            }
        })
        .detach();
        let mut view = SettingsView {
            focus: cx.focus_handle(),
            fields: Vec::new(),
            adding,
            servers: Vec::new(),
            syntax: false,
            picked: None,
            find,
            changed_only: false,
            narrow: false,
            scroll: ScrollHandle::new(),
            go_to: None,
            at: None,
            keys,
        };
        view.sync(window, cx);
        view
    }

    /// Scrolls to the section `title`, with every setting shown again.
    pub(crate) fn go_to(
        &mut self,
        title: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_all(window, cx);
        self.go_to = Some(title);
        self.at = Some(title);
    }

    /// Shows the settings that have the words of `text`.
    pub(crate) fn find_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.show_all(window, cx);
        self.find
            .update(cx, |find, cx| find.set_value(text.to_owned(), window, cx));
        self.find(window, cx);
    }

    /// Puts the cursor in the box settings are found by, over what it has.
    pub(crate) fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.update(cx, |find, cx| {
            find.focus(window, cx);
            find.select_all(window, cx);
        });
    }

    /// Empties the box settings are found by, and leaves it.
    fn end_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.focus_handle(cx).is_focused(window) {
            return cx.propagate();
        }
        self.find
            .update(cx, |find, cx| find.set_value("", window, cx));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn show_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.changed_only = false;
        self.find
            .update(cx, |find, cx| find.set_value("", window, cx));
        cx.notify();
    }

    /// The sections and their rows, all of them.
    fn sections(
        &self,
        settings: &Settings,
        cx: &mut Context<Self>,
    ) -> Vec<(&'static str, Vec<Row>)> {
        vec![
            ("Appearance", appearance(settings, cx)),
            ("Colors", self.colors(cx)),
            ("Editing", self.editing(settings, cx)),
            ("Diffs", diffs(settings, cx)),
            ("Agents", self.agents(settings, cx)),
            ("Notifications", notifications(settings, cx)),
            (GITHUB, self.github(settings, cx)),
            ("Repositories", self.of_repositories(settings, cx)),
            ("Language servers", self.language_servers(settings, cx)),
            ("Key bindings", self.key_bindings(cx)),
            ("App", self.app(settings, cx)),
        ]
    }

    fn editing(&self, settings: &Settings, cx: &mut Context<Self>) -> Vec<Row> {
        vec![
            flag(
                settings,
                Flag::Vim,
                "settings-vim",
                "Vim mode",
                "Code views are modal, with vim's keys.",
                cx,
            ),
            self.text(
                Text::Leader,
                "Leader key",
                "What <leader> stands for in key bindings, e.g. space.",
                cx,
            ),
            flag(
                settings,
                Flag::RelativeLineNumbers,
                "settings-relative",
                "Relative line numbers",
                "Lines are numbered from the cursor's.",
                cx,
            ),
            flag(
                settings,
                Flag::WrapLines,
                "settings-wrap",
                "Wrap lines",
                "Long lines of code go on below instead of scrolling sideways.",
                cx,
            ),
            flag(
                settings,
                Flag::CloseBrackets,
                "settings-close",
                "Close brackets",
                "Typing ( [ { or a quote adds the closing one.",
                cx,
            ),
            tab_width(settings, cx),
            self.text(
                Text::Editor,
                "Your editor",
                "What Open in Your Editor runs, e.g. code. Empty: $VISUAL or $EDITOR.",
                cx,
            ),
        ]
    }

    fn agents(&self, settings: &Settings, cx: &mut Context<Self>) -> Vec<Row> {
        let links = [
            (LinksTo::GitHub, "GitHub"),
            (LinksTo::Web, "The web app"),
            (LinksTo::Desktop, "This app"),
        ]
        .map(|(links, label)| {
            let id = format!("settings-links-{}", links.name());
            let chosen = settings.agent.links == links;
            (Choice::Links(links), id, label, chosen)
        });
        vec![
            self.text(
                Text::AgentCommand,
                "Command",
                "What Start Agent Here runs, by your shell in the repository.",
                cx,
            ),
            self.text(
                Text::AgentTerminal,
                "Terminal",
                "What it runs in, e.g. kitty, or iTerm on macOS. Empty: the system's.",
                cx,
            ),
            options(
                named(
                    "GitHub links lead to",
                    "agent.links",
                    "The links agents give you.",
                ),
                links,
                cx,
            ),
            flag(
                settings,
                Flag::Raise,
                "settings-raise",
                "Raise windows",
                "Agents may bring a window forward, not only have it ask for attention.",
                cx,
            ),
            flag(
                settings,
                Flag::FollowAgent,
                "settings-follow",
                "Follow agents",
                "While you use the window too, not only with a bar that says where they went.",
                cx,
            ),
        ]
    }

    fn github(&self, settings: &Settings, cx: &mut Context<Self>) -> Vec<Row> {
        let token = settings.github.token;
        let sources = TOKEN_SOURCES.map(|(source, label)| {
            let id = format!("settings-token-{source:?}").to_lowercase();
            (Choice::TokenSource(source), id, label, token == source)
        });
        let account = crate::account::row(cx);
        let account =
            account.map(|row| Row::new("account sign in out login permissions", false, row));
        let mut rows: Vec<Row> = account.into_iter().collect();
        rows.extend([
            options(named("Token from", "github.token", ""), sources, cx),
            self.text(
                Text::TokenEnv,
                "Token variable",
                "The environment variable the token is read from, when it is from there.",
                cx,
            ),
        ]);
        rows.extend(self.hosts(settings, cx));
        rows.extend([
            flag(
                settings,
                Flag::ReadAhead,
                "settings-read-ahead",
                "Read ahead",
                "Read pull requests that ask for your review, and your own you opened before, \
                 before you open them.",
                cx,
            ),
            flag(
                settings,
                Flag::Avatars,
                "settings-avatars",
                "Account pictures",
                "Beside the names of accounts on github.com.",
                cx,
            ),
        ]);
        rows.extend(Self::searches(settings, cx));
        rows.extend([self.text(
            Text::WebUrl,
            "Web app",
            "Where Copy Web App Link leads. Empty: no such links.",
            cx,
        )]);
        rows
    }

    /// The searches kept beside For You's choices, each with a button that takes it out.
    fn searches(settings: &Settings, cx: &mut Context<Self>) -> Vec<Row> {
        let searches = settings.github.searches.iter().enumerate();
        let searches = searches.map(|(at, search)| {
            let choice = Choice::DropSearch(search.clone());
            let remove = Button::new(("settings-drop-search", at))
                .debug_selector(move || format!("settings-drop-search-{at}"))
                .small()
                .outline()
                .label("Remove")
                .on_click(cx.listener(move |_, _, window, cx| {
                    let choice = choice.clone();
                    let set = crate::appearance::SetSetting { choice };
                    window.dispatch_action(Box::new(set), cx);
                }));
            let row = h_flex()
                .gap_2()
                .child(rows::label("Search in For You", "github.searches"))
                .child(div().w(wide(rows::BOX)).truncate().child(search.clone()))
                .child(remove);
            Row::new(
                &format!("search in for you {search} github.searches"),
                true,
                row,
            )
        });
        searches.collect()
    }

    fn of_repositories(&self, settings: &Settings, cx: &mut Context<Self>) -> Vec<Row> {
        let mut rows = vec![
            flag(
                settings,
                Flag::RestoreTabs,
                "settings-restore",
                "Restore tabs",
                "A repository opens with the tabs it had.",
                cx,
            ),
            self.text(
                Text::CloneDir,
                "Clone folder",
                "Clones go in it, each as OWNER/NAME.",
                cx,
            ),
            flag(
                settings,
                Flag::CloneSsh,
                "settings-clone-ssh",
                "Clone with ssh",
                "Before https is tried.",
                cx,
            ),
            self.text(
                Text::TestsCommand,
                "Test command",
                "What Run Tests runs, by your shell at the repository's root. Empty: by its \
                 files, e.g. cargo test.",
                cx,
            ),
            Row::note("Repositories with a test command of their own:", cx),
        ];
        rows.extend(self.repositories(cx));
        rows.push(Row::note(
            "Tickets of another tracker that are links: what one starts with, and its page, \
             <num> in place of the number.",
            cx,
        ));
        rows.extend(self.tickets(cx));
        rows
    }

    fn language_servers(&self, settings: &Settings, cx: &mut Context<Self>) -> Vec<Row> {
        let mut rows = vec![flag(
            settings,
            Flag::LanguageServers,
            "settings-lsp",
            "Start servers",
            "They find definitions and references, which are else searched for by name.",
            cx,
        )];
        rows.extend(self.servers(settings, cx));
        rows.push(Row::note(
            "The command of each language's server; empty starts none. A change is for servers \
             started after it: Restart Language Server starts one again.",
            cx,
        ));
        rows.extend(self.not_offered(settings, cx));
        rows
    }

    /// What is of the app itself.
    fn app(&self, settings: &Settings, cx: &mut Context<Self>) -> Vec<Row> {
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
        let mut rows = vec![flag(
            settings,
            Flag::CheckForUpdates,
            "settings-update",
            "Look for updates",
            "Once a day.",
            cx,
        )];
        if cfg!(target_os = "linux") {
            let of = named("Display server", "display", "Read when the app starts.");
            rows.push(options(of, display, cx));
        }
        rows.push(self.text(
            Text::Socket,
            "Socket",
            "What commands and agents reach the app through, e.g. ~/.detente/detente.sock. \
             Empty: the default place. Read when the app starts.",
            cx,
        ));
        rows
    }
}

fn appearance(settings: &Settings, cx: &Context<SettingsView>) -> Vec<Row> {
    let (font, defaults) = (&settings.font, Font::default());
    let themes = [
        (ThemeChoice::System, "System"),
        (ThemeChoice::Light, "Light"),
        (ThemeChoice::Dark, "Dark"),
    ]
    .map(|(theme, label)| {
        let id = format!("settings-theme-{label}").to_lowercase();
        (Choice::Theme(theme), id, label, settings.theme == theme)
    });
    let scheme = |dark: bool| {
        let (of, id, palette) = match dark {
            true => (
                named("Dark syntax colors", "colors.dark.syntax_scheme", ""),
                "settings-syntax-dark",
                &settings.colors.dark,
            ),
            false => (
                named("Light syntax colors", "colors.light.syntax_scheme", ""),
                "settings-syntax-light",
                &settings.colors.light,
            ),
        };
        let name = (palette.syntax_scheme.as_deref()).filter(|name| *name != "default");
        let default = name.map(|_| Choice::SyntaxScheme {
            dark,
            name: "default".into(),
        });
        let list = crate::ChooseSyntaxColorsOf { dark };
        let name = name.unwrap_or("The theme's own");
        chosen(of, name.to_owned(), id, list, default, cx)
    };
    let family = |of: Named, family: &str, default: &str| {
        let shown = if family.is_empty() { default } else { family };
        (of, shown.to_owned(), !family.is_empty())
    };
    let (code, code_family, code_set) = family(
        named("Code font", "font.code_family", ""),
        &font.code_family,
        "The system's monospace",
    );
    let (own, own_family, own_set) = family(
        named("Window font", "font.family", ""),
        &font.family,
        "The code font",
    );
    vec![
        options(named("Theme", "theme", ""), themes, cx),
        scheme(false),
        scheme(true),
        chosen(
            code,
            code_family,
            "settings-code-font",
            crate::ChooseCodeFont,
            code_set.then(|| Choice::CodeFamily(String::new())),
            cx,
        ),
        rows::size(
            named("Code font size", "font.code_size", ""),
            (font.code_size, defaults.code_size),
            "settings-code-size",
            crate::ChooseCodeFontSize,
            Choice::CodeSize,
            cx,
        ),
        chosen(
            own,
            own_family,
            "settings-font",
            crate::ChooseWindowFont,
            own_set.then(|| Choice::Family(String::new())),
            cx,
        ),
        rows::size(
            named("Window font size", "font.size", ""),
            (font.size, defaults.size),
            "settings-size",
            crate::ChooseWindowFontSize,
            Choice::Size,
            cx,
        ),
    ]
}

fn tab_width(settings: &Settings, cx: &Context<SettingsView>) -> Row {
    let widths = [(2, "2"), (4, "4"), (8, "8")].map(|(width, label)| {
        let id = format!("settings-tab-width-{width}");
        let chosen = settings.tab_width == width;
        (Choice::TabWidth(width), id, label, chosen)
    });
    let about = "The columns between the tab stops of code. The file takes any from 1 to 16.";
    let mut row = options(named("Tab width", "tab_width", about), widths, cx);
    // The default is not the first of them.
    row.changed = settings.tab_width != Settings::default().tab_width;
    row
}

fn diffs(settings: &Settings, cx: &Context<SettingsView>) -> Vec<Row> {
    vec![
        flag(
            settings,
            Flag::SideBySide,
            "settings-side-by-side",
            "Side by side",
            "Diffs open with the old and new versions beside each other.",
            cx,
        ),
        flag(
            settings,
            Flag::AllFiles,
            "settings-all-files",
            "All files",
            "Diffs open with every file in one scroll.",
            cx,
        ),
    ]
}

fn notifications(settings: &Settings, cx: &Context<SettingsView>) -> Vec<Row> {
    vec![
        flag(
            settings,
            Flag::NotifyAgent,
            "settings-notify-agent",
            "Agents",
            "An agent's questions, tours, and patches.",
            cx,
        ),
        flag(
            settings,
            Flag::NotifyChecks,
            "settings-notify-checks",
            "Checks",
            "The checks of the pull request in front, or tests you ran, finished.",
            cx,
        ),
        flag(
            settings,
            Flag::NotifyReviews,
            "settings-notify-reviews",
            "Reviews",
            "Your review is asked for, replies and mentions, and what is said on your pull requests.",
            cx,
        ),
    ]
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = cx.try_global::<AppSettings>();
        let path = state.and_then(|s| s.path.clone());
        let unread = state.and_then(|s| s.file_error().map(str::to_owned));
        let settings = crate::settings::settings(cx);
        let theme = cx.theme();
        let (muted, border, mark) = (theme.muted_foreground, theme.border, theme.info);
        let (hover, selected) = (theme.list_hover, theme.list_active);
        let note = move |text: SharedString| div().text_sm().text_color(muted).child(text);
        let open_file = Button::new("settings-file")
            .small()
            .outline()
            .label("Open File")
            .disabled(path.is_none())
            .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::OpenSettings), cx));
        let file = h_flex()
            .min_w_0()
            .gap_2()
            .children((!self.narrow || unread.is_some()).then(|| {
                note(match &path {
                    Some(path) => crate::start::home_relative(path).into(),
                    None => "There is no settings file.".into(),
                })
                .min_w_0()
                .truncate()
            }))
            .child(open_file);
        let narrow = wide(NARROW).to_pixels(window.rem_size());
        let page = v_flex()
            .track_focus(&self.focus)
            .key_context(crate::SETTINGS_CONTEXT)
            .debug_selector(|| "settings".into())
            .on_action(cx.listener(|this, _: &crate::Cancel, window, cx| this.end_find(window, cx)))
            .size_full()
            .relative()
            .child(crate::chrome::measured(cx, move |this, width| {
                let was = std::mem::replace(&mut this.narrow, width < narrow);
                was != this.narrow
            }));
        if let Some(error) = unread {
            let error = div().text_color(cx.theme().danger).child(error);
            return (page.p_4().gap_4().child(file).child(error)).child(note(
                "Nothing can be changed here until the file is fixed.".into(),
            ));
        }

        let sections = self.sections(&settings, cx);
        let changes: usize = (sections.iter())
            .map(|(_, rows)| rows.iter().filter(|row| row.changed).count())
            .sum();
        let typed = self.find.read(cx).value().trim().to_lowercase();
        let changed_only = self.changed_only;
        let all = typed.is_empty() && !changed_only;
        let found: Vec<(&'static str, Vec<Row>)> = (sections.into_iter())
            .map(|(title, mut rows)| {
                if !all {
                    rows.retain(|row| (row.changed || !changed_only) && row.matches(title, &typed));
                }
                (title, rows)
            })
            .filter(|(_, rows)| !rows.is_empty())
            .collect();
        if let Some(title) = self.go_to.take()
            && let Some(at) = found.iter().position(|(known, _)| *known == title)
        {
            self.scroll.scroll_to_top_of_item(at);
        }
        // The last ones cannot be scrolled to the top.
        let at = (self.at).or_else(|| Some(found.get(self.scroll.top_item())?.0));
        let links = found.iter().map(|(title, _)| {
            let title = *title;
            let id = format!("settings-to-{title}");
            div()
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id)
                .px_2()
                .py_0p5()
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .hover(move |link| link.bg(hover))
                .when(at == Some(title), |link| link.bg(selected))
                .child(title)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.go_to = Some(title);
                    this.at = Some(title);
                    cx.notify();
                }))
        });
        let links = v_flex()
            .flex_none()
            .w(wide(SECTIONS))
            .p_2()
            .gap_0p5()
            .children(links);
        let find = Input::new(&self.find)
            .small()
            .cleanable(true)
            .prefix(Icon::from(IconName::Search).xsmall().text_color(muted));
        let only = Button::new("settings-changed")
            .small()
            .outline()
            .label(format!("Changed {changes}"))
            .tooltip("Show only what the settings file changes")
            .selected(changed_only)
            .debug_selector(|| "settings-changed".into())
            .on_click(cx.listener(|this, _, _, cx| {
                this.changed_only = !this.changed_only;
                this.scroll.set_offset(Default::default());
                this.at = None;
                cx.notify();
            }));
        let top = h_flex()
            .px_4()
            .py_2()
            .gap_2()
            .justify_between()
            .border_b_1()
            .border_color(border)
            .child(
                h_flex()
                    .min_w_0()
                    .gap_2()
                    .child(
                        div()
                            .w(wide(280.))
                            .min_w(wide(120.))
                            .debug_selector(|| "settings-find".into())
                            .child(find),
                    )
                    .child(only),
            )
            .child(file);
        let none = found.is_empty().then(|| {
            let said = match changed_only && typed.is_empty() {
                true => "The settings file changes nothing.",
                false => "No setting matches.",
            };
            let show = Button::new("settings-show-all")
                .small()
                .outline()
                .label("Show All")
                .debug_selector(|| "settings-show-all".into())
                .on_click(cx.listener(|this, _, window, cx| this.show_all(window, cx)));
            h_flex().gap_2().child(note(said.into())).child(show)
        });
        let sections = found.into_iter().map(|(title, rows)| {
            // A bar beside those the file changes.
            let rows = rows.into_iter().map(|row| {
                div()
                    .pl_2()
                    .border_l_2()
                    .border_color(if row.changed { mark } else { mark.opacity(0.) })
                    .child(row.element)
            });
            v_flex()
                .min_w(wide(LEAST))
                .gap_2()
                .child(
                    div()
                        .pl_2p5()
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(title),
                )
                .children(rows)
        });
        let body = v_flex()
            .id("settings-sections")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(cx.listener(|this, _, _, cx| {
                this.at = None;
                cx.notify();
            }))
            .border_l_1()
            .border_color(border)
            .p_4()
            .gap_6()
            .children(sections)
            .children(none);
        page.child(top).child(
            h_flex()
                .flex_1()
                .min_h_0()
                .items_start()
                .children((!self.narrow).then_some(links))
                .child(body),
        )
    }
}
