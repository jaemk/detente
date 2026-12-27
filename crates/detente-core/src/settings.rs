//! The settings file (WORKSP-12): `$XDG_CONFIG_HOME/detente/config.toml`, or
//! `~/.config/detente/config.toml` without it, or the file `DETENTE_CONFIG` names.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub mod schemes;

/// A settings file with every option commented out, to start one from.
pub const SAMPLE: &str = include_str!("sample.toml");

/// Names the settings file in place of the default.
pub const CONFIG_ENV: &str = "DETENTE_CONFIG";

/// Which theme the app shows (WORKSP-11).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    /// The system's light or dark appearance, following it when it changes.
    #[default]
    System,
    Light,
    Dark,
}

/// Which display server the app connects to on Linux (WORKSP-7).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayChoice {
    /// Wayland when there is one, except X11 where only X11 lets a window come forward (see
    /// [`Settings::uses_x11`]).
    #[default]
    Auto,
    Wayland,
    X11,
}

/// Where the GitHub token comes from (ARCH-3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenSource {
    /// The keychain, else `gh auth token`, else the environment variable.
    #[default]
    Auto,
    /// `gh auth token`.
    Gh,
    /// The environment variable [`GitHub::token_env`] names.
    Env,
    /// The token `detente auth set-token` stored in the system keychain.
    Keychain,
}

/// GitHub access (ARCH-3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GitHub {
    pub token: TokenSource,
    /// The environment variable the token is read from.
    pub token_env: String,
    /// Whether the pull requests that ask for the user's review are read, and their commits
    /// fetched, when they are listed, before the user opens them (REVIEW-1).
    pub read_ahead: bool,
    /// Whether the pictures of github.com's accounts show beside their names (REVIEW-1).
    pub avatars: bool,
    /// The searches of pull requests that For You offers beside its own choices (REVIEW-1).
    pub searches: Vec<String>,
    /// The GitHub Enterprise hosts, by name. No token is found for a host not here.
    pub hosts: BTreeMap<String, Host>,
}

/// Where the token of a GitHub Enterprise host comes from. Never github.com's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Host {
    pub token: TokenSource,
    /// The environment variable the token is read from; none by default, so that
    /// github.com's is not sent to another host.
    pub token_env: Option<String>,
}

impl GitHub {
    /// Whether `other` finds the same tokens.
    pub fn same_tokens(&self, other: &GitHub) -> bool {
        let of = |github: &GitHub| (github.token, github.token_env.clone(), github.hosts.clone());
        of(self) == of(other)
    }

    fn check(&self) -> Result<(), String> {
        if self.searches.iter().any(|search| search.trim().is_empty()) {
            return Err("github.searches: a search is empty".into());
        }
        for (name, host) in &self.hosts {
            let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
            if name.starts_with(['.', '-']) || !name.chars().all(plain) || !name.contains('.') {
                return Err(format!("github.hosts.{name:?}: not a host's name"));
            }
            let github = ["github.com", "api.github.com", "ssh.github.com"];
            if github.iter().any(|g| name.eq_ignore_ascii_case(g)) {
                return Err(format!(
                    "github.hosts.{name:?}: github.com's token is set by [github]"
                ));
            }
            if host.token == TokenSource::Env && host.token_env.is_none() {
                return Err(format!(
                    "github.hosts.{name:?}: token = \"env\" needs token_env"
                ));
            }
        }
        Ok(())
    }
}

impl Default for GitHub {
    fn default() -> Self {
        GitHub {
            token: TokenSource::Auto,
            token_env: "GITHUB_TOKEN".into(),
            read_ahead: true,
            avatars: true,
            searches: Vec::new(),
            hosts: BTreeMap::new(),
        }
    }
}

/// Language servers (ARCH-4): started for the work tree when one of its files is shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Lsp {
    /// Whether servers are started; when not, definitions and references are searched for
    /// with `git grep`.
    pub enabled: bool,
    /// The command of each language's server, by the language's name, in place of its
    /// default ([`crate::lsp::LANGUAGES`]); an empty command starts none.
    pub servers: BTreeMap<String, Vec<String>>,
    /// What each language's server is configured with, by the language's name: a table,
    /// given to it as JSON.
    pub settings: BTreeMap<String, serde_json::Value>,
    /// The programs of servers not installed that are not offered to be installed.
    pub dont_ask: Vec<String>,
}

impl Default for Lsp {
    fn default() -> Self {
        Lsp {
            enabled: true,
            servers: BTreeMap::new(),
            settings: BTreeMap::new(),
            dont_ask: Vec::new(),
        }
    }
}

impl Lsp {
    fn check(&self) -> Result<(), String> {
        let servers = self.servers.keys().map(|name| ("lsp.servers", name));
        let settings = self.settings.keys().map(|name| ("lsp.settings", name));
        for (table, name) in servers.chain(settings) {
            if !crate::lsp::LANGUAGES.iter().any(|l| l.name == name) {
                let known: Vec<&str> = crate::lsp::LANGUAGES.iter().map(|l| l.name).collect();
                return Err(format!(
                    "{table}: unknown language `{name}`; one of {}",
                    known.join(", ")
                ));
            }
        }
        if let Some((name, _)) = self.settings.iter().find(|(_, v)| !v.is_object()) {
            return Err(format!("lsp.settings.{name} is not a table"));
        }
        Ok(())
    }
}

/// Diff views (WORKSP-8).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DiffSettings {
    /// Whether diff views open with the old and new versions side by side; switching a view
    /// sets this for the views opened after it, until the app quits.
    pub side_by_side: bool,
    /// Whether diff views open with every file in one scroll.
    pub all_files: bool,
}

/// The site that shows pull requests on a phone (WORKSP-12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Web {
    /// The site's address; empty for none, so no web app links are offered.
    pub url: String,
}

impl Default for Web {
    fn default() -> Self {
        Web {
            url: "https://detente.kominick.com".into(),
        }
    }
}

impl Web {
    /// The page of the site for the page at `url` on github.com, when there is a site and it
    /// shows such pages: a pull request, an issue, an Actions run, a commit, a comparison, or a
    /// repository, its files, commits, branches, and releases, and the lists of those. A place in
    /// the page (`#issuecomment-1`, `#L12`) is kept. A list that is filtered has no page, nor does
    /// what is at a branch whose name may go on in the path ([`crate::links::is_whole_rev`]).
    pub fn link(&self, url: &str) -> Option<String> {
        let site = self.url.trim().trim_end_matches('/');
        let rest = url.strip_prefix("https://github.com/")?;
        let (rest, place) = match rest.find('#') {
            Some(at) => rest.split_at(at),
            None => (rest, ""),
        };
        crate::clones::parse_repository(url)?;
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let path = path.trim_end_matches('/');
        let parts: Vec<&str> = path.split('/').collect();
        let [owner, name, what @ ..] = &parts[..] else {
            return None;
        };
        let name = name.strip_suffix(".git").unwrap_or(name);
        let number = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
        // A part of a path as a query has it: escaped already, but for what only a query reads.
        let given = |parts: &[&str]| parts.join("/").replace('&', "%26").replace('+', "%2B");
        let at = |page: &str, rev: &str, path: &[&str]| {
            let path = match path {
                [] => String::new(),
                path => format!("&path={}", given(path)),
            };
            format!("{page}/{owner}/{name}?ref={}{path}", given(&[rev]))
        };
        let page = match what {
            [] => format!("code/{owner}/{name}"),
            ["tree", rev] => at("code", rev, &[]),
            ["tree" | "blob", rev, path @ ..] if crate::links::is_whole_rev(rev) => {
                at("code", rev, path)
            }
            ["commits", rev] => at("commits", rev, &[]),
            ["commits", rev, path @ ..] if crate::links::is_whole_rev(rev) => {
                at("commits", rev, path)
            }
            ["releases", "tag", tag @ ..] if !tag.is_empty() => {
                format!("releases/{owner}/{name}?tag={}", given(tag))
            }
            [list] if query.is_empty() => {
                let page = match *list {
                    "pulls" => "pr",
                    "actions" => "runs",
                    "issues" | "commits" | "branches" | "releases" => list,
                    _ => return None,
                };
                format!("{page}/{owner}/{name}")
            }
            ["pull", n, ..] if number(n) => format!("pr/{owner}/{name}/{n}"),
            ["issues", n] if number(n) => format!("issue/{owner}/{name}/{n}"),
            ["actions", "runs", id, ..] if number(id) => format!("run/{owner}/{name}/{id}"),
            ["commit", sha] if !sha.is_empty() => format!("commit/{owner}/{name}/{sha}"),
            ["compare", range @ ..] if !range.is_empty() => {
                format!("compare/{owner}/{name}/{}", range.join("/"))
            }
            _ => return None,
        };
        (!site.is_empty()).then(|| format!("{site}/{page}{place}"))
    }
}

/// Where repositories are cloned to, and how (REVIEW-11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Clones {
    /// The folder clones go in, as `OWNER/NAME`.
    pub dir: String,
    /// Whether ssh is tried before https.
    pub ssh: bool,
}

impl Default for Clones {
    fn default() -> Self {
        Clones {
            dir: "~/src".into(),
            ssh: false,
        }
    }
}

impl Clones {
    /// `dir`, with `~/` as the home directory.
    pub fn folder(&self) -> Result<PathBuf, String> {
        let home = std::env::var_os("HOME").filter(|home| !home.is_empty());
        let dir = match (self.dir.strip_prefix("~/"), home) {
            (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
            _ => PathBuf::from(&self.dir),
        };
        (dir.is_absolute()).then_some(dir).ok_or_else(|| {
            format!(
                "clone.dir: `{}` is not a folder that is absolute or starts with ~/",
                self.dir
            )
        })
    }
}

/// Looking for a newer release (WORKSP-16).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Update {
    /// Whether the app asks GitHub once a day, on its own.
    pub check: bool,
}

impl Default for Update {
    fn default() -> Self {
        Update { check: true }
    }
}

/// Where the links to GitHub that agents give the user lead (AGENT-12).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinksTo {
    #[default]
    GitHub,
    /// The site [`Web::url`] names.
    Web,
    /// The app, by `detente://` links.
    Desktop,
}

impl LinksTo {
    pub fn name(self) -> &'static str {
        match self {
            LinksTo::GitHub => "github",
            LinksTo::Web => "web",
            LinksTo::Desktop => "desktop",
        }
    }
}

/// The agent started from a window (AGENT-11), and what any agent is told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Agent {
    /// What starts it, run by the user's shell.
    pub command: String,
    /// The terminal it runs in: a program, or on macOS an application's name; empty: the
    /// system's.
    pub terminal: String,
    pub links: LinksTo,
}

impl Default for Agent {
    fn default() -> Self {
        Agent {
            command: "claude".into(),
            terminal: String::new(),
            links: LinksTo::default(),
        }
    }
}

/// Running a repository's tests (REVIEW-12).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tests {
    /// What runs them, in the user's shell at the repository's root; empty: the usual command
    /// for its files ([`crate::runs::command`]).
    pub command: String,
    /// A repository's own command, by its name on GitHub (`owner/name`) or its directory's.
    pub repositories: BTreeMap<String, String>,
}

/// Desktop notifications, sent when the window they are about is not active (WORKSP-7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Notify {
    /// A question, tour, patch, or findings from the agent.
    pub agent: bool,
    /// The checks of the pull request in front, or tests the user ran, finished.
    pub checks: bool,
    /// A review asked of you, a reply in a thread of yours, or a review of your pull request.
    pub reviews: bool,
}

impl Default for Notify {
    fn default() -> Self {
        Notify {
            agent: true,
            checks: true,
            reviews: true,
        }
    }
}

/// The settings. A key missing from the file has its default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub theme: ThemeChoice,
    /// Whether the agent may bring a window to the foreground (WORKSP-7). When not, the window
    /// asks for attention instead.
    pub raise: bool,
    /// Whether an agent's moves take effect while the user is using the window (WORKSP-7).
    /// When not, they wait for the user to go to them.
    pub follow_agent: bool,
    /// Desktop notifications.
    pub notify: Notify,
    /// Whether code views are modal, with vim's keys (WORKSP-12).
    pub vim: bool,
    /// Whether code views number lines by their distance from the cursor's line, which shows
    /// its own number (WORKSP-3).
    pub relative_line_numbers: bool,
    /// Whether code views wrap long lines, but those of large files (WORKSP-3). When not, they
    /// scroll sideways.
    pub wrap_lines: bool,
    /// Whether typing an opening bracket or a quote in a code view adds its closing one
    /// (WORKSP-3).
    pub close_brackets: bool,
    /// How many columns apart tab stops are in code (WORKSP-3), from 1 to 16.
    pub tab_width: u8,
    /// The user's own editor (WORKSP-19), a program with its arguments
    /// ([`crate::editor::opening`]); empty: `$VISUAL` or `$EDITOR`.
    pub editor: String,
    /// Whether opening a repository shows again the tabs its window had (WORKSP-1).
    pub restore_tabs: bool,
    /// The display server to connect to on Linux, read when the app starts.
    pub display: DisplayChoice,
    /// The app's socket (ARCH-6), an absolute path or one under `~/`; empty: the default
    /// place ([`crate::ipc::socket_path`]). Read when the app starts and by each command.
    pub socket: String,
    /// Where the GitHub token comes from.
    pub github: GitHub,
    /// Language servers (ARCH-4).
    pub lsp: Lsp,
    /// Diff views.
    pub diff: DiffSettings,
    /// The site that shows pull requests on a phone.
    pub web: Web,
    /// Looking for a newer release.
    pub update: Update,
    pub clone: Clones,
    /// The agent started from a window.
    pub agent: Agent,
    /// Running a repository's tests.
    pub tests: Tests,
    /// The tickets of other trackers that are links where text names them (REVIEW-16): what one
    /// starts with, to the address of its page ([`crate::tickets::Tickets`]).
    pub tickets: BTreeMap<String, String>,
    /// The window's and the code's fonts (WORKSP-11).
    pub font: Font,
    /// Colors in place of the light and dark themes' own (WORKSP-11).
    pub colors: Colors,
    /// The keystroke `<leader>` stands for in [`Settings::keys`], as vim's `mapleader`.
    pub leader: String,
    /// Key bindings added to or removed from the defaults: by key context (`global` for
    /// bindings in every context), keystrokes to an action name, or to `""` to remove the
    /// bindings of those keystrokes there.
    pub keys: BTreeMap<String, BTreeMap<String, String>>,
}

/// The `tab_width` of settings that do not give one.
pub const TAB_WIDTH: u8 = 4;

/// The widths `tab_width` takes.
const TAB_WIDTHS: std::ops::RangeInclusive<u8> = 1..=16;

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: ThemeChoice::System,
            raise: true,
            follow_agent: true,
            notify: Notify::default(),
            vim: false,
            relative_line_numbers: false,
            wrap_lines: true,
            close_brackets: true,
            tab_width: TAB_WIDTH,
            editor: String::new(),
            restore_tabs: true,
            display: DisplayChoice::Auto,
            socket: String::new(),
            github: GitHub::default(),
            lsp: Lsp::default(),
            diff: DiffSettings::default(),
            web: Web::default(),
            update: Update::default(),
            clone: Clones::default(),
            agent: Agent::default(),
            tests: Tests::default(),
            tickets: BTreeMap::new(),
            font: Font::default(),
            colors: Colors::default(),
            leader: "\\".into(),
            keys: BTreeMap::new(),
        }
    }
}

/// `keystrokes` with each `<leader>` in it replaced by `leader`, e.g. `<leader> f` with the
/// leader `space` is `space f`.
pub fn with_leader(keystrokes: &str, leader: &str) -> String {
    keystrokes
        .split_whitespace()
        .map(|k| if k == "<leader>" { leader } else { k })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The fonts (WORKSP-11): families by name, sizes in pixels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Font {
    /// The window's font; empty: the code's.
    pub family: String,
    /// The window's text size.
    pub size: u16,
    /// The code's font; empty: the system's monospace font.
    pub code_family: String,
    /// The code's text size.
    pub code_size: u16,
}

impl Default for Font {
    fn default() -> Self {
        Font {
            family: String::new(),
            size: 13,
            code_family: String::new(),
            code_size: 13,
        }
    }
}

/// The smallest and largest font sizes the settings take, in pixels.
pub const FONT_SIZES: std::ops::RangeInclusive<u16> = 6..=72;

impl Font {
    fn check(&self) -> Result<(), String> {
        for (name, size) in [("size", self.size), ("code_size", self.code_size)] {
            if !FONT_SIZES.contains(&size) {
                return Err(format!(
                    "font.{name}: {size} is not from {} to {} pixels",
                    FONT_SIZES.start(),
                    FONT_SIZES.end()
                ));
            }
        }
        Ok(())
    }
}

/// Color overrides for each theme.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Colors {
    pub light: Palette,
    pub dark: Palette,
}

/// Colors in place of a theme's, each `#rgb`, `#rrggbb`, or `#rrggbbaa`; a color not given is
/// the theme's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Palette {
    pub background: Option<String>,
    pub foreground: Option<String>,
    /// The highlight styles (WORKSP-4), which other parts of the window share: `focus` is the
    /// theme's primary color, `error` its danger color, `added` its success color, and
    /// `removed` its red.
    pub focus: Option<String>,
    pub info: Option<String>,
    pub warning: Option<String>,
    pub error: Option<String>,
    pub added: Option<String>,
    pub removed: Option<String>,
    /// A built-in syntax color scheme ([`schemes::SCHEMES`]) in place of the theme's; `default`
    /// is the theme's.
    pub syntax_scheme: Option<String>,
    /// Syntax colors by token kind ([`SYNTAX_KINDS`]), over the scheme's.
    pub syntax: BTreeMap<String, String>,
}

/// A color a [`Palette`] may give.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    /// One of [`THEME_COLORS`].
    Theme(&'static str),
    /// The syntax color of one of [`SYNTAX_KINDS`].
    Syntax(&'static str),
}

/// The theme colors of a [`Palette`].
pub const THEME_COLORS: [&str; 8] = [
    "background",
    "foreground",
    "focus",
    "info",
    "warning",
    "error",
    "added",
    "removed",
];

impl Palette {
    /// The color given for `color`: not a syntax scheme's.
    pub fn given(&self, color: Color) -> Option<&str> {
        match color {
            Color::Theme(name) => self
                .theme_colors()
                .find_map(|(known, value)| (known == name).then_some(value)),
            Color::Syntax(kind) => self.syntax.get(kind).map(String::as_str),
        }
    }

    /// The syntax colors given, by token kind: the scheme's, with [`Palette::syntax`] over them.
    pub fn syntax_colors(&self) -> BTreeMap<String, String> {
        let mut colors = self
            .syntax_scheme
            .as_deref()
            .and_then(schemes::find)
            .map(schemes::Scheme::colors)
            .unwrap_or_default();
        colors.extend(self.syntax.clone());
        colors
    }

    /// The theme colors given, by name.
    pub fn theme_colors(&self) -> impl Iterator<Item = (&'static str, &str)> {
        let colors = [
            &self.background,
            &self.foreground,
            &self.focus,
            &self.info,
            &self.warning,
            &self.error,
            &self.added,
            &self.removed,
        ];
        (THEME_COLORS.into_iter().zip(colors))
            .filter_map(|(name, color)| Some((name, color.as_deref()?)))
    }

    fn check(&self, theme: &str) -> Result<(), String> {
        if let Some(name) = self.syntax_scheme.as_deref()
            && name != "default"
            && schemes::find(name).is_none()
        {
            let names: Vec<&str> = schemes::SCHEMES.iter().map(|s| s.name).collect();
            return Err(format!(
                "colors.{theme}.syntax_scheme: unknown scheme `{name}`; one of default, {}",
                names.join(", ")
            ));
        }
        let syntax = self.syntax.iter().map(|(kind, color)| {
            if SYNTAX_KINDS.contains(&kind.as_str()) {
                Ok((kind.as_str(), color.as_str()))
            } else {
                Err(format!(
                    "colors.{theme}.syntax: unknown token kind `{kind}`"
                ))
            }
        });
        let theme_colors = self.theme_colors().map(|(name, color)| Ok((name, color)));
        for color in theme_colors.chain(syntax) {
            let (name, color) = color?;
            if !is_color(color) {
                return Err(format!(
                    "colors.{theme}: `{name}` is `{color}`, not a color like `#rrggbb`"
                ));
            }
        }
        Ok(())
    }
}

/// The token kinds syntax colors are given for.
pub const SYNTAX_KINDS: &[&str] = &[
    "attribute",
    "boolean",
    "comment",
    "comment.doc",
    "constant",
    "constructor",
    "embedded",
    "emphasis",
    "emphasis.strong",
    "enum",
    "function",
    "hint",
    "keyword",
    "label",
    "link_text",
    "link_uri",
    "number",
    "operator",
    "predictive",
    "preproc",
    "primary",
    "property",
    "punctuation",
    "punctuation.bracket",
    "punctuation.delimiter",
    "punctuation.list_marker",
    "punctuation.special",
    "string",
    "string.escape",
    "string.regex",
    "string.special",
    "string.special.symbol",
    "tag",
    "tag.doctype",
    "text.code.span",
    "text.literal",
    "title",
    "type",
    "variable",
    "variable.special",
    "variant",
];

/// Whether `text` is `#` and 3, 6, or 8 hex digits.
fn is_color(text: &str) -> bool {
    text.strip_prefix('#').is_some_and(|hex| {
        matches!(hex.len(), 3 | 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit())
    })
}

impl Settings {
    /// Whether the app connects to the X server (through Xwayland) in a session that has a
    /// Wayland compositor (`wayland`) and an X server (`x11`), on the desktop `desktop`
    /// (`XDG_CURRENT_DESKTOP`).
    ///
    /// GNOME's compositor gives a Wayland window that asks to come forward no focus unless a
    /// key or button was just pressed in the app, so an agent cannot raise one. It does honor
    /// the request from an X11 window. So with `display = "auto"`, X11 is used on GNOME while
    /// `raise` is on.
    pub fn uses_x11(&self, wayland: bool, x11: bool, desktop: &str) -> bool {
        match self.display {
            DisplayChoice::X11 => x11,
            DisplayChoice::Wayland => !wayland && x11,
            DisplayChoice::Auto => {
                let gnome = desktop
                    .split(':')
                    .any(|name| name.eq_ignore_ascii_case("gnome"));
                x11 && (!wayland || (self.raise && gnome))
            }
        }
    }

    /// Reads settings from TOML `text`.
    pub fn parse(text: &str) -> Result<Settings, String> {
        let settings: Settings = toml::from_str(text).map_err(|e| e.to_string())?;
        settings.colors.light.check("light")?;
        settings.colors.dark.check("dark")?;
        settings.lsp.check()?;
        settings.font.check()?;
        settings.github.check()?;
        for (start, address) in &settings.tickets {
            crate::tickets::check(start, address)?;
        }
        if !TAB_WIDTHS.contains(&settings.tab_width) {
            return Err(format!(
                "tab_width: {} is not from {} to {}",
                settings.tab_width,
                TAB_WIDTHS.start(),
                TAB_WIDTHS.end()
            ));
        }
        socket_path(&settings.socket, Path::new("/"))?;
        Ok(settings)
    }

    /// Reads the settings file at `path`; the defaults when there is none. An error does not
    /// name the file.
    pub fn load(path: &Path) -> Result<Settings, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Settings::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Where the settings file is, when a directory for it is known.
pub fn path() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    if let Some(path) = var(CONFIG_ENV) {
        return Some(PathBuf::from(path));
    }
    let dir = var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| var("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(dir.join("detente").join("config.toml"))
}

/// The socket path the setting `socket` names, with `~/` as `home`: `None` when it is empty.
pub fn socket_path(socket: &str, home: &Path) -> Result<Option<PathBuf>, String> {
    if socket.is_empty() {
        return Ok(None);
    }
    let path = match socket.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(socket),
    };
    if !path.is_absolute() || path.file_name().is_none() || socket.ends_with('/') {
        return Err(format!(
            "socket: `{socket}` is not a file path that is absolute or starts with ~/"
        ));
    }
    Ok(Some(path))
}

/// The socket path the settings file names (the setting `socket`): `None` when there is no
/// file, it does not set one, or it is not valid TOML. Only this key is read, so a mistake
/// elsewhere in the file does not move the socket.
pub fn configured_socket() -> Result<Option<PathBuf>, String> {
    let Some(file) = path() else {
        return Ok(None);
    };
    let Ok(text) = std::fs::read_to_string(&file) else {
        return Ok(None);
    };
    let Ok(table) = text.parse::<toml::Table>() else {
        return Ok(None);
    };
    let at = |error: String| format!("{}: {error}", file.display());
    match table.get("socket") {
        None => Ok(None),
        Some(toml::Value::String(socket)) => {
            let home = std::env::var_os("HOME").filter(|home| !home.is_empty());
            match (socket.starts_with("~/"), home) {
                (true, None) => Err(at("socket: starts with ~/ but HOME is not set".into())),
                (_, home) => {
                    let home = home.map(PathBuf::from).unwrap_or_default();
                    socket_path(socket, &home).map_err(at)
                }
            }
        }
        Some(_) => Err(at("socket: not a string".into())),
    }
}

/// Writes [`SAMPLE`] to `path`, and the directories holding it, when there is no file there; a
/// file already there is left alone.
pub fn start_file(path: &Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    match std::fs::File::create_new(path) {
        Ok(mut file) => std::io::Write::write_all(&mut file, SAMPLE.as_bytes()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

/// A yes or no setting the app's settings tab switches (WORKSP-12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flag {
    Vim,
    RelativeLineNumbers,
    WrapLines,
    CloseBrackets,
    RestoreTabs,
    Raise,
    FollowAgent,
    /// [`Notify::agent`].
    NotifyAgent,
    /// [`Notify::checks`].
    NotifyChecks,
    /// [`Notify::reviews`].
    NotifyReviews,
    /// [`DiffSettings::side_by_side`].
    SideBySide,
    /// [`DiffSettings::all_files`].
    AllFiles,
    /// [`GitHub::read_ahead`].
    ReadAhead,
    /// [`GitHub::avatars`].
    Avatars,
    /// [`Lsp::enabled`].
    LanguageServers,
    /// [`Update::check`].
    CheckForUpdates,
    /// [`Clones::ssh`].
    CloneSsh,
}

impl Flag {
    /// The table and key of the settings file holding the flag.
    fn place(self) -> (&'static [&'static str], &'static str) {
        match self {
            Flag::Vim => (&[], "vim"),
            Flag::RelativeLineNumbers => (&[], "relative_line_numbers"),
            Flag::WrapLines => (&[], "wrap_lines"),
            Flag::CloseBrackets => (&[], "close_brackets"),
            Flag::RestoreTabs => (&[], "restore_tabs"),
            Flag::Raise => (&[], "raise"),
            Flag::FollowAgent => (&[], "follow_agent"),
            Flag::NotifyAgent => (&["notify"], "agent"),
            Flag::NotifyChecks => (&["notify"], "checks"),
            Flag::NotifyReviews => (&["notify"], "reviews"),
            Flag::SideBySide => (&["diff"], "side_by_side"),
            Flag::AllFiles => (&["diff"], "all_files"),
            Flag::ReadAhead => (&["github"], "read_ahead"),
            Flag::Avatars => (&["github"], "avatars"),
            Flag::LanguageServers => (&["lsp"], "enabled"),
            Flag::CheckForUpdates => (&["update"], "check"),
            Flag::CloneSsh => (&["clone"], "ssh"),
        }
    }

    /// Its key in the settings file, with its table's, e.g. `diff.side_by_side`.
    pub fn name(self) -> String {
        dotted(self.place())
    }

    /// The flag's value in `settings`.
    pub fn get(self, settings: &Settings) -> bool {
        match self {
            Flag::Vim => settings.vim,
            Flag::RelativeLineNumbers => settings.relative_line_numbers,
            Flag::WrapLines => settings.wrap_lines,
            Flag::CloseBrackets => settings.close_brackets,
            Flag::RestoreTabs => settings.restore_tabs,
            Flag::Raise => settings.raise,
            Flag::FollowAgent => settings.follow_agent,
            Flag::NotifyAgent => settings.notify.agent,
            Flag::NotifyChecks => settings.notify.checks,
            Flag::NotifyReviews => settings.notify.reviews,
            Flag::SideBySide => settings.diff.side_by_side,
            Flag::AllFiles => settings.diff.all_files,
            Flag::ReadAhead => settings.github.read_ahead,
            Flag::Avatars => settings.github.avatars,
            Flag::LanguageServers => settings.lsp.enabled,
            Flag::CheckForUpdates => settings.update.check,
            Flag::CloneSsh => settings.clone.ssh,
        }
    }
}

fn dotted((table, key): (&[&str], &str)) -> String {
    [table, &[key]].concat().join(".")
}

/// A setting that is a text, typed in the app's settings tab (WORKSP-12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Text {
    /// [`Settings::leader`].
    Leader,
    /// [`Settings::editor`].
    Editor,
    /// [`Settings::socket`].
    Socket,
    /// [`Web::url`].
    WebUrl,
    /// [`Clones::dir`].
    CloneDir,
    /// [`Agent::command`].
    AgentCommand,
    /// [`Agent::terminal`].
    AgentTerminal,
    /// [`Tests::command`].
    TestsCommand,
    /// [`GitHub::token_env`].
    TokenEnv,
}

impl Text {
    /// The table and key of the settings file holding it.
    fn place(self) -> (&'static [&'static str], &'static str) {
        match self {
            Text::Leader => (&[], "leader"),
            Text::Editor => (&[], "editor"),
            Text::Socket => (&[], "socket"),
            Text::WebUrl => (&["web"], "url"),
            Text::CloneDir => (&["clone"], "dir"),
            Text::AgentCommand => (&["agent"], "command"),
            Text::AgentTerminal => (&["agent"], "terminal"),
            Text::TestsCommand => (&["tests"], "command"),
            Text::TokenEnv => (&["github"], "token_env"),
        }
    }

    /// Its key in the settings file, with its table's, e.g. `clone.dir`.
    pub fn name(self) -> String {
        dotted(self.place())
    }

    /// The text in `settings`.
    pub fn get(self, settings: &Settings) -> &str {
        match self {
            Text::Leader => &settings.leader,
            Text::Editor => &settings.editor,
            Text::Socket => &settings.socket,
            Text::WebUrl => &settings.web.url,
            Text::CloneDir => &settings.clone.dir,
            Text::AgentCommand => &settings.agent.command,
            Text::AgentTerminal => &settings.agent.terminal,
            Text::TestsCommand => &settings.tests.command,
            Text::TokenEnv => &settings.github.token_env,
        }
    }

    /// Whether `text` can be it. The file is not refused for these, as what they are for says
    /// so when it is used; typed, that is said at once.
    fn check(self, text: &str) -> Result<(), String> {
        match self {
            Text::WebUrl if !text.is_empty() => {
                let host = (text.strip_prefix("https://")).or_else(|| text.strip_prefix("http://"));
                match host.is_some_and(|host| !host.is_empty()) {
                    true => Ok(()),
                    false => Err("an address starts with https://, or is empty for none".into()),
                }
            }
            Text::CloneDir => {
                let (dir, ssh) = (text.to_owned(), false);
                Clones { dir, ssh }.folder().map(drop)
            }
            Text::AgentCommand | Text::Leader if text.is_empty() => {
                Err("it cannot be empty".into())
            }
            Text::TokenEnv => check_variable(text),
            _ => Ok(()),
        }
    }
}

/// Whether `name` can be an environment variable's.
fn check_variable(name: &str) -> Result<(), String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_';
    match !name.is_empty() && name.chars().all(plain) {
        true => Ok(()),
        false => Err(format!("`{name}` is not an environment variable's name")),
    }
}

/// A setting chosen in the app (WORKSP-11).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Theme(ThemeChoice),
    /// [`Palette::syntax_scheme`] of the dark theme, else of the light one.
    SyntaxScheme {
        dark: bool,
        name: String,
    },
    /// A color of the dark theme, else of the light one, `None` for the theme's.
    Color {
        dark: bool,
        color: Color,
        value: Option<String>,
    },
    /// [`Font::family`].
    Family(String),
    /// [`Font::size`].
    Size(u16),
    /// [`Font::code_family`].
    CodeFamily(String),
    /// [`Font::code_size`].
    CodeSize(u16),
    /// [`Settings::tab_width`].
    TabWidth(u8),
    /// A program added to [`Lsp::dont_ask`].
    DontAsk(String),
    /// A program taken out of [`Lsp::dont_ask`].
    AskAgain(String),
    /// A search added to [`GitHub::searches`].
    KeepSearch(String),
    /// A search taken out of [`GitHub::searches`].
    DropSearch(String),
    /// [`Lsp::servers`]: a language's name and its server's command, empty to start none,
    /// `None` for the default.
    Server(String, Option<Vec<String>>),
    /// [`Lsp::settings`]: a language's name and what its server is configured with, as
    /// [`server_settings`] gives it. Without a setting in it, the table is taken out.
    ServerSettings(String, String),
    Flag(Flag, bool),
    /// [`GitHub::token`].
    TokenSource(TokenSource),
    /// [`Settings::display`].
    Display(DisplayChoice),
    /// [`Agent::links`].
    Links(LinksTo),
    Text(Text, String),
    /// [`Tests::repositories`]: a repository's name and its command, `None` to take it out.
    RepositoryTests(String, Option<String>),
    /// [`Settings::tickets`]: what tickets start with and the address of their pages, `None` to
    /// take it out.
    Ticket(String, Option<String>),
    /// [`Settings::keys`]: `keys` in `context` and the action they are bound to, empty to remove
    /// their bindings, `None` to take what the file says of them out.
    Key {
        context: String,
        keys: String,
        action: Option<String>,
    },
    /// [`GitHub::hosts`]: a host's name, and where its token is from, `None` to take it out.
    Host(String, Option<Host>),
}

impl Choice {
    /// Whether another token may be found once it is made.
    pub fn is_of_token(&self) -> bool {
        matches!(
            self,
            Choice::TokenSource(_) | Choice::Text(Text::TokenEnv, _) | Choice::Host(..)
        )
    }
}

impl TokenSource {
    /// Its name in the settings file.
    fn name(self) -> &'static str {
        match self {
            TokenSource::Auto => "auto",
            TokenSource::Gh => "gh",
            TokenSource::Env => "env",
            TokenSource::Keychain => "keychain",
        }
    }
}

/// `text` with the sample's commented line of `key` in `table` in effect, so it is written
/// there, and not after the sample's or above the file's first comment. `None` without one, or
/// when the key is set already.
fn commented_line(text: &str, table: &[&str], key: &str) -> Option<String> {
    let header = format!("[{}]", table.join("."));
    let commented = format!("# {key} = ");
    let mut inside = table.is_empty();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if line.starts_with('[') {
            inside = !table.is_empty() && line.starts_with(&header);
        } else if inside && line.starts_with(&commented) {
            let set = format!("{}{}", &text[..at], &text[at + "# ".len()..]);
            return Settings::parse(&set).is_ok().then_some(set);
        }
        at += line.len();
    }
    None
}

/// The table of `file` at `path`, e.g. `[colors.dark]`, made when there is none.
fn table_at<'a>(
    file: &'a mut toml_edit::DocumentMut,
    path: &[&str],
) -> Result<&'a mut dyn toml_edit::TableLike, String> {
    let mut at = file.as_item_mut();
    for (i, name) in path.iter().enumerate() {
        let inline = at.is_inline_table();
        // Only the last one's header is written.
        let outer = i + 1 < path.len();
        at = (at.as_table_like_mut().ok_or("a setting is not a table")?)
            .entry(name)
            .or_insert_with(|| {
                if inline {
                    return toml_edit::value(toml_edit::InlineTable::new());
                }
                let mut table = toml_edit::Table::new();
                table.set_implicit(outer);
                toml_edit::Item::Table(table)
            });
    }
    at.as_table_like_mut()
        .ok_or_else(|| format!("{} is not a table", path.join(".")))
}

/// The list `all` with `one` at its end, unless it is there, or without it.
fn listing(mut all: Vec<String>, one: &str, add: bool) -> toml_edit::Item {
    if !add {
        all.retain(|known| known != one);
    } else if !all.iter().any(|known| known == one) {
        all.push(one.to_owned());
    }
    toml_edit::value(toml_edit::Array::from_iter(all))
}

/// Writes `choice` to the settings file at `path`, starting one when there is none
/// ([`start_file`]). The rest of the file stays as it is, comments included. A file whose
/// settings cannot be read is left alone.
pub fn write_choice(path: &Path, choice: &Choice) -> Result<(), String> {
    start_file(path).map_err(|e| e.to_string())?;
    let mut text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let unread = |e: String| format!("the settings cannot be read: {e}");
    Settings::parse(&text).map_err(unread)?;
    let font: &[&str] = &["font"];
    let context_table;
    let hosts: &[&str] = &["github", "hosts"];
    // Taken out when there is no value.
    let (table, key, value): (&[&str], &str, Option<toml_edit::Item>) = match choice {
        Choice::Theme(theme) => {
            let name = match theme {
                ThemeChoice::System => "system",
                ThemeChoice::Light => "light",
                ThemeChoice::Dark => "dark",
            };
            (&[], "theme", Some(toml_edit::value(name)))
        }
        Choice::SyntaxScheme { dark, name } => {
            let theme: &[&str] = match dark {
                true => &["colors", "dark"],
                false => &["colors", "light"],
            };
            (theme, "syntax_scheme", Some(toml_edit::value(name)))
        }
        Choice::Color { dark, color, value } => {
            let (table, key): (&[&str], _) = match (dark, color) {
                (true, Color::Theme(name)) => (&["colors", "dark"], name),
                (false, Color::Theme(name)) => (&["colors", "light"], name),
                (true, Color::Syntax(kind)) => (&["colors", "dark", "syntax"], kind),
                (false, Color::Syntax(kind)) => (&["colors", "light", "syntax"], kind),
            };
            (table, key, value.as_ref().map(toml_edit::value))
        }
        Choice::Family(family) => (font, "family", Some(toml_edit::value(family))),
        Choice::Size(size) => (font, "size", Some(toml_edit::value(i64::from(*size)))),
        Choice::CodeFamily(family) => (font, "code_family", Some(toml_edit::value(family))),
        Choice::CodeSize(size) => (font, "code_size", Some(toml_edit::value(i64::from(*size)))),
        Choice::TabWidth(width) => (&[], "tab_width", Some(toml_edit::value(i64::from(*width)))),
        Choice::DontAsk(program) | Choice::AskAgain(program) => {
            let programs = Settings::parse(&text).map_err(unread)?.lsp.dont_ask;
            let add = matches!(choice, Choice::DontAsk(_));
            (&["lsp"], "dont_ask", Some(listing(programs, program, add)))
        }
        Choice::KeepSearch(search) | Choice::DropSearch(search) => {
            let searches = Settings::parse(&text).map_err(unread)?.github.searches;
            let add = matches!(choice, Choice::KeepSearch(_));
            let searches = listing(searches, search, add);
            (&["github"], "searches", Some(searches))
        }
        Choice::Server(language, command) => {
            let command = (command.as_ref())
                .map(|command| toml_edit::value(toml_edit::Array::from_iter(command)));
            (&["lsp", "servers"], language, command)
        }
        Choice::ServerSettings(language, body) => {
            let mut file: toml_edit::DocumentMut = text.parse().map_err(of_toml)?;
            put_server_settings(&mut file, language, body)?;
            return write_checked(path, &file);
        }
        Choice::Flag(flag, on) => {
            let (table, key) = flag.place();
            (table, key, Some(toml_edit::value(*on)))
        }
        Choice::TokenSource(source) => {
            (&["github"], "token", Some(toml_edit::value(source.name())))
        }
        Choice::Display(display) => {
            let name = match display {
                DisplayChoice::Auto => "auto",
                DisplayChoice::Wayland => "wayland",
                DisplayChoice::X11 => "x11",
            };
            (&[], "display", Some(toml_edit::value(name)))
        }
        Choice::Links(links) => (&["agent"], "links", Some(toml_edit::value(links.name()))),
        Choice::Text(setting, text) => {
            setting.check(text)?;
            let (table, key) = setting.place();
            (table, key, Some(toml_edit::value(text)))
        }
        Choice::RepositoryTests(name, command) => {
            if name.trim().is_empty() || command.as_ref().is_some_and(|c| c.trim().is_empty()) {
                return Err("a repository needs a name and a command".into());
            }
            let command = command.as_ref().map(toml_edit::value);
            (&["tests", "repositories"], name, command)
        }
        Choice::Ticket(start, address) => {
            (&["tickets"], start, address.as_ref().map(toml_edit::value))
        }
        Choice::Key {
            context,
            keys,
            action,
        } => {
            context_table = ["keys", context.as_str()];
            (&context_table, keys, action.as_ref().map(toml_edit::value))
        }
        Choice::Host(name, None) => (hosts, name, None),
        Choice::Host(name, Some(host)) => {
            if let Some(variable) = &host.token_env {
                check_variable(variable)?;
            }
            // What it has stays, with its comments.
            let mut file: toml_edit::DocumentMut = text.parse().map_err(of_toml)?;
            let table = table_at(&mut file, &["github", "hosts", name])?;
            put(table, "token", Some(toml_edit::value(host.token.name())));
            put(
                table,
                "token_env",
                host.token_env.as_ref().map(toml_edit::value),
            );
            return write_checked(path, &file);
        }
    };
    if let Some(set) = value
        .as_ref()
        .and_then(|_| commented_line(&text, table, key))
    {
        text = set;
    }
    let mut file: toml_edit::DocumentMut = text.parse().map_err(of_toml)?;
    put(table_at(&mut file, table)?, key, value);
    write_checked(path, &file)
}

/// The table `[lsp.settings.LANGUAGE]` of the settings file `text`, as toml of its own: its
/// settings with their comments, and the headers of the tables in it without its name. Empty
/// when there is none.
pub fn server_settings(text: &str, language: &str) -> Result<String, String> {
    let file: toml_edit::DocumentMut = text.parse().map_err(of_toml)?;
    let table = (file.get("lsp")).and_then(|lsp| {
        lsp.get("settings")?
            .get(language)?
            .clone()
            .into_table()
            .ok()
    });
    let Some(mut table) = table else {
        return Ok(String::new());
    };
    table.set_dotted(false);
    table.decor_mut().clear();
    let text = toml_edit::DocumentMut::from(table).to_string();
    Ok(text.trim_start_matches('\n').to_owned())
}

/// Puts `body` in place of what [`server_settings`] gives of `file`.
fn put_server_settings(
    file: &mut toml_edit::DocumentMut,
    language: &str,
    body: &str,
) -> Result<(), String> {
    let body: toml_edit::DocumentMut = body.parse().map_err(|e| format!("{e}"))?;
    // It would go with the next table of the file.
    if !body
        .trailing()
        .as_str()
        .unwrap_or_default()
        .trim()
        .is_empty()
    {
        return Err("a comment is kept only above a setting".into());
    }
    let mut table = body.into_table();
    let settings: &[&str] = &["lsp", "settings"];
    if table.is_empty() {
        let has = (file.get("lsp")).and_then(|lsp| lsp.get("settings")?.get(language));
        if has.is_some() {
            table_at(file, settings)?.remove(language);
        }
        return Ok(());
    }
    // Made as one that is not there is, then replaced.
    table_at(file, &[settings, &[language]].concat())?;
    let parent = table_at(file, settings)?;
    let was = parent.get_mut(language).ok_or("there is no table")?;
    match was {
        toml_edit::Item::Table(was) if !was.is_dotted() => {
            follow(&mut table);
            table.set_position(was.position());
            *table.decor_mut() = was.decor().clone();
            *was = table;
        }
        // Within a line, which has no room for comments.
        was => {
            let mut table = table.into_inline_table();
            table.fmt();
            *was = toml_edit::value(table);
        }
    }
    Ok(())
}

/// Has the tables in `table` written after it, in their order.
fn follow(table: &mut toml_edit::Table) {
    for (_, item) in table.iter_mut() {
        match item {
            toml_edit::Item::Table(table) => {
                table.set_position(None);
                follow(table);
            }
            toml_edit::Item::ArrayOfTables(tables) => {
                for table in tables.iter_mut() {
                    table.set_position(None);
                    follow(table);
                }
            }
            _ => {}
        }
    }
}

fn of_toml(error: toml_edit::TomlError) -> String {
    format!("the settings cannot be read: {error}")
}

/// Sets `key` of `table`, or takes it out without a `value`. Changed in place, so the comments
/// over the key and after its value stay.
fn put(table: &mut dyn toml_edit::TableLike, key: &str, value: Option<toml_edit::Item>) {
    let Some(mut value) = value else {
        table.remove(key);
        return;
    };
    match table.get_mut(key) {
        Some(item) => {
            if let (Some(old), Some(new)) = (item.as_value(), value.as_value_mut()) {
                *new.decor_mut() = old.decor().clone();
            }
            *item = value;
        }
        None => {
            table.insert(key, value);
        }
    }
}

/// Writes `file` to `path` when it reads as settings.
fn write_checked(path: &Path, file: &toml_edit::DocumentMut) -> Result<(), String> {
    let text = file.to_string();
    Settings::parse(&text)?;
    replace(path, &text).map_err(|e| e.to_string())
}

/// Puts `text` in the file at `path` in one step: the apps that watch it never read half of it,
/// and a full disk leaves it as it was. A link to it, as dotfiles are often kept, stays one.
fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    let path = std::fs::canonicalize(path)?;
    let permissions = std::fs::metadata(&path)?.permissions();
    if permissions.readonly() {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(format!(".{}.partial", std::process::id()));
    let partial = path.with_file_name(name);
    let written = std::fs::write(&partial, text)
        .and_then(|()| std::fs::set_permissions(&partial, permissions))
        .and_then(|()| std::fs::rename(&partial, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tab_width_is_kept_to_what_can_be_shown() {
        assert_eq!(Settings::parse("").unwrap().tab_width, 4);
        assert_eq!(Settings::parse("tab_width = 8").unwrap().tab_width, 8);
        for width in ["0", "17"] {
            assert_eq!(
                Settings::parse(&format!("tab_width = {width}")),
                Err(format!("tab_width: {width} is not from 1 to 16"))
            );
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "vim = true\n").unwrap();
        write_choice(&path, &Choice::TabWidth(2)).unwrap();
        assert_eq!(Settings::load(&path).unwrap().tab_width, 2);
    }

    #[test]
    fn a_chosen_font_is_written_and_the_rest_of_the_file_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new").join("config.toml");
        // No file yet: the sample, with the choice on its line.
        write_choice(&path, &Choice::CodeFamily("Fira \"Code\"".into())).unwrap();
        let font = Settings::load(&path).unwrap().font;
        assert_eq!(font.code_family, "Fira \"Code\"");
        let text = std::fs::read_to_string(&path).unwrap();
        let line = "# code_family = \"\"     #";
        let chosen = "code_family = 'Fira \"Code\"'     #";
        assert!(SAMPLE.contains(line));
        assert_eq!(text, SAMPLE.replace(line, chosen));

        let before =
            "# mine\nvim = true\n\n[font]\n# for the laptop\ncode_size = 12 # small\n\n[diff]\n";
        std::fs::write(&path, before).unwrap();
        write_choice(&path, &Choice::CodeSize(15)).unwrap();
        write_choice(&path, &Choice::Family("Inter".into())).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "# mine\nvim = true\n\n[font]\n# for the laptop\ncode_size = 15 # small\n\
             family = \"Inter\"\n\n[diff]\n"
        );

        std::fs::write(&path, "vim = true\n").unwrap();
        write_choice(&path, &Choice::Size(16)).unwrap();
        let settings = Settings::load(&path).unwrap();
        assert!(settings.vim);
        assert_eq!(settings.font.size, 16);

        // Neither a size out of bounds nor a file that does not parse is written.
        assert!(write_choice(&path, &Choice::Size(100)).is_err());
        assert_eq!(Settings::load(&path).unwrap().font.size, 16);
        std::fs::write(&path, "vim = \n").unwrap();
        let error = write_choice(&path, &Choice::Size(14)).unwrap_err();
        assert!(error.starts_with("the settings cannot be read"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "vim = \n");
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_settings_file_stays_a_link_and_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let dotfiles = dir.path().join("dotfiles");
        std::fs::create_dir(&dotfiles).unwrap();
        let real = dotfiles.join("detente.toml");
        std::fs::write(&real, "vim = true\n").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        let path = dir.path().join("config.toml");
        std::os::unix::fs::symlink(&real, &path).unwrap();
        write_choice(&path, &Choice::Theme(ThemeChoice::Dark)).unwrap();
        assert!(std::fs::symlink_metadata(&path).unwrap().is_symlink());
        let text = std::fs::read_to_string(&real).unwrap();
        assert_eq!(text, "vim = true\ntheme = \"dark\"\n");
        let mode = std::fs::metadata(&real).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // Nothing is left beside it.
        assert_eq!(std::fs::read_dir(&dotfiles).unwrap().count(), 1);

        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o400)).unwrap();
        assert!(write_choice(&path, &Choice::Theme(ThemeChoice::Light)).is_err());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), text);
    }

    #[test]
    fn a_chosen_theme_and_syntax_scheme_are_written_in_their_tables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let scheme = |dark, name: &str| Choice::SyntaxScheme {
            dark,
            name: name.into(),
        };
        let written = |before: &str, choices: &[Choice]| {
            std::fs::write(&path, before).unwrap();
            for choice in choices {
                write_choice(&path, choice).unwrap();
            }
            std::fs::read_to_string(&path).unwrap()
        };
        let dark = Choice::Theme(ThemeChoice::Dark);
        assert_eq!(
            written("vim = true\n", &[dark.clone(), scheme(true, "nord")]),
            "vim = true\ntheme = \"dark\"\n\n[colors.dark]\nsyntax_scheme = \"nord\"\n"
        );
        assert_eq!(
            written(
                "theme = \"light\" # day\n[colors]\ndark = { error = \"#f00\" }\n",
                &[dark, scheme(true, "nord"), scheme(false, "one-light")]
            ),
            "theme = \"dark\" # day\n[colors]\ndark = { error = \"#f00\" , syntax_scheme = \"nord\" }\n\n\
             [colors.light]\nsyntax_scheme = \"one-light\"\n"
        );
        // In a file started from the sample, the theme is set where the sample has it.
        let light = Choice::Theme(ThemeChoice::Light);
        assert_eq!(
            written(SAMPLE, &[Choice::Theme(ThemeChoice::Dark), light]),
            SAMPLE.replace("# theme = \"system\"", "theme = \"light\"")
        );
        // Tables given in other ways take it too.
        for before in [
            "colors = { light = { error = \"#f00\" } }\n",
            "colors.light.error = \"#f00\"\n",
            "[colors.dark.syntax]\nkeyword = \"#f00\"\n",
            SAMPLE,
        ] {
            written(before, &[scheme(true, "nord"), scheme(true, "dracula")]);
            let colors = Settings::load(&path).unwrap().colors;
            assert_eq!(
                colors.dark.syntax_scheme.as_deref(),
                Some("dracula"),
                "{before}"
            );
        }
        assert!(write_choice(&path, &scheme(true, "nordd")).is_err());
    }

    #[test]
    fn typed_texts_are_written_in_their_places() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let texts = [
            (Text::Leader, "space"),
            (Text::Editor, "code -r"),
            (Text::Socket, "~/.detente/s.sock"),
            (Text::WebUrl, "https://example.com"),
            (Text::CloneDir, "/srv/src"),
            (Text::AgentCommand, "claude --resume"),
            (Text::AgentTerminal, "kitty"),
            (Text::TestsCommand, "make \"test\""),
            (Text::TokenEnv, "GH_PAT"),
        ];
        // In a new file, each on the sample's line, whose comment stays.
        for (setting, text) in texts {
            write_choice(&path, &Choice::Text(setting, text.into())).unwrap();
        }
        let written = std::fs::read_to_string(&path).unwrap();
        assert_eq!(written.lines().count(), SAMPLE.lines().count());
        let line = "socket = \"~/.detente/s.sock\"           # the app's socket";
        assert!(written.contains(line), "{written}");
        let settings = Settings::load(&path).unwrap();
        for (setting, text) in texts {
            assert_eq!(setting.get(&settings), text);
        }
        write_choice(&path, &Choice::Display(DisplayChoice::X11)).unwrap();
        assert_eq!(Settings::load(&path).unwrap().display, DisplayChoice::X11);
        for links in [LinksTo::Web, LinksTo::Desktop, LinksTo::GitHub] {
            write_choice(&path, &Choice::Links(links)).unwrap();
            assert_eq!(Settings::load(&path).unwrap().agent.links, links);
        }

        // What cannot be one is said, and not written.
        let was = std::fs::read_to_string(&path).unwrap();
        for (setting, text) in [
            (Text::Socket, "relative"),
            (Text::WebUrl, "example.com"),
            (Text::WebUrl, "https://"),
            (Text::CloneDir, "src"),
            (Text::CloneDir, ""),
            (Text::AgentCommand, ""),
            (Text::Leader, ""),
            (Text::TokenEnv, "$GH_PAT"),
        ] {
            let choice = Choice::Text(setting, text.into());
            assert!(write_choice(&path, &choice).is_err(), "{choice:?}");
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), was);
        write_choice(&path, &Choice::Text(Text::WebUrl, String::new())).unwrap();
        assert_eq!(Settings::load(&path).unwrap().web.url, "");
    }

    #[test]
    fn repositories_and_hosts_are_added_changed_and_taken_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let read = || std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            &path,
            "# mine\n[tests.repositories]\n# all\n\"o/n\" = \"make\" # ok\n",
        )
        .unwrap();
        let tests = |name: &str, command: Option<&str>| {
            Choice::RepositoryTests(name.into(), command.map(Into::into))
        };
        write_choice(&path, &tests("o/n", Some("make test"))).unwrap();
        write_choice(&path, &tests("site", Some("npm test"))).unwrap();
        assert_eq!(
            read(),
            "# mine\n[tests.repositories]\n# all\n\"o/n\" = \"make test\" # ok\nsite = \"npm test\"\n"
        );
        write_choice(&path, &tests("o/n", None)).unwrap();
        assert_eq!(
            read(),
            "# mine\n[tests.repositories]\nsite = \"npm test\"\n"
        );
        assert!(write_choice(&path, &tests(" ", Some("make"))).is_err());
        assert!(write_choice(&path, &tests("o/n", Some(" "))).is_err());

        let ticket = |address: Option<&str>| Choice::Ticket("AB-".into(), address.map(Into::into));
        std::fs::write(&path, "vim = true\n").unwrap();
        write_choice(&path, &ticket(Some("https://a.b/<num>"))).unwrap();
        assert_eq!(
            read(),
            "vim = true\n\n[tickets]\nAB- = \"https://a.b/<num>\"\n"
        );
        assert!(write_choice(&path, &ticket(Some("a.b"))).is_err());
        write_choice(&path, &ticket(None)).unwrap();
        assert!(Settings::load(&path).unwrap().tickets.is_empty());

        let host = |token, token_env: Option<&str>| {
            let token_env = token_env.map(Into::into);
            Choice::Host("ghe.example.com".into(), Some(Host { token, token_env }))
        };
        std::fs::write(&path, "vim = true\n").unwrap();
        write_choice(&path, &host(TokenSource::Auto, None)).unwrap();
        // Both at once, as the one needs the other.
        assert!(write_choice(&path, &host(TokenSource::Env, None)).is_err());
        write_choice(&path, &host(TokenSource::Env, Some("GHE"))).unwrap();
        assert_eq!(
            read(),
            "vim = true\n\n[github.hosts.\"ghe.example.com\"]\ntoken = \"env\"\ntoken_env = \"GHE\"\n"
        );
        write_choice(&path, &host(TokenSource::Gh, None)).unwrap();
        assert!(!read().contains("token_env"));
        assert!(write_choice(&path, &host(TokenSource::Env, Some("a b"))).is_err());
        write_choice(&path, &Choice::Host("ghe.example.com".into(), None)).unwrap();
        assert!(Settings::load(&path).unwrap().github.hosts.is_empty());
        let github = Choice::Host("github.com".into(), Some(Host::default()));
        assert!(write_choice(&path, &github).is_err());
    }

    #[test]
    fn a_switched_flag_and_a_token_source_are_written_in_their_places() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let flags = [
            Flag::Vim,
            Flag::RelativeLineNumbers,
            Flag::WrapLines,
            Flag::CloseBrackets,
            Flag::RestoreTabs,
            Flag::Raise,
            Flag::FollowAgent,
            Flag::NotifyAgent,
            Flag::NotifyChecks,
            Flag::NotifyReviews,
            Flag::SideBySide,
            Flag::AllFiles,
            Flag::ReadAhead,
            Flag::Avatars,
            Flag::LanguageServers,
            Flag::CheckForUpdates,
            Flag::CloneSsh,
        ];
        // In a file started from the sample, and in one without the tables.
        for before in [SAMPLE, "# mine\n"] {
            std::fs::write(&path, before).unwrap();
            for flag in flags {
                let was = flag.get(&Settings::load(&path).unwrap());
                write_choice(&path, &Choice::Flag(flag, !was)).unwrap();
                assert_eq!(flag.get(&Settings::load(&path).unwrap()), !was, "{flag:?}");
            }
            let source = Choice::TokenSource(TokenSource::Keychain);
            write_choice(&path, &source).unwrap();
            let settings = Settings::load(&path).unwrap();
            assert_eq!(settings.github.token, TokenSource::Keychain);
        }
        // A top-level flag is set where the sample has it.
        std::fs::write(&path, SAMPLE).unwrap();
        write_choice(&path, &Choice::Flag(Flag::Vim, true)).unwrap();
        let line = "# vim = false           # true:";
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            SAMPLE.replace(line, "vim = true           # true:")
        );
    }

    #[test]
    fn the_socket_setting_is_an_absolute_path_or_one_under_home() {
        let home = Path::new("/home/me");
        assert_eq!(socket_path("", home), Ok(None));
        assert_eq!(
            socket_path("~/.detente/detente.sock", home),
            Ok(Some(PathBuf::from("/home/me/.detente/detente.sock")))
        );
        assert_eq!(
            socket_path("/run/detente.sock", home),
            Ok(Some(PathBuf::from("/run/detente.sock")))
        );
        for bad in ["detente.sock", "~", "~/", "/"] {
            assert!(socket_path(bad, home).is_err(), "{bad}");
        }
        assert!(Settings::parse("socket = \"detente.sock\"\n").is_err());
        let set = Settings::parse("socket = \"~/.detente/detente.sock\"\n").unwrap();
        assert_eq!(set.socket, "~/.detente/detente.sock");
    }

    #[test]
    fn a_syntax_scheme_colors_every_kind_under_the_colors_given() {
        let settings = Settings::parse(
            "[colors.dark]\nsyntax_scheme = \"nord\"\n[colors.dark.syntax]\nkeyword = \"#ff0000\"\n",
        )
        .unwrap();
        let colors = settings.colors.dark.syntax_colors();
        assert_eq!(colors["keyword"], "#ff0000");
        assert_eq!(colors["string"], "#a3be8c");
        assert!(settings.colors.light.syntax_colors().is_empty());
        let default = Settings::parse("[colors.light]\nsyntax_scheme = \"default\"\n").unwrap();
        assert!(default.colors.light.syntax_colors().is_empty());
        let error = Settings::parse("[colors.light]\nsyntax_scheme = \"nordd\"\n").unwrap_err();
        assert!(
            error.starts_with(
                "colors.light.syntax_scheme: unknown scheme `nordd`; one of default, "
            ),
            "{error}"
        );
    }

    #[test]
    fn a_settings_file_is_started_from_the_sample_and_then_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("detente").join("config.toml");
        start_file(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), SAMPLE);
        std::fs::write(&path, "theme = \"dark\"\n").unwrap();
        start_file(&path).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "theme = \"dark\"\n"
        );
    }

    #[test]
    fn pages_on_github_have_pages_on_the_phone_site() {
        let web = Web::default();
        assert_eq!(
            web.link("https://github.com/o/r.s/pull/12").as_deref(),
            Some("https://detente.kominick.com/pr/o/r.s/12")
        );
        let other = Settings::parse("[web]\nurl = \"https://phone.example/\"\n").unwrap();
        assert_eq!(
            other.web.link("https://github.com/o/r/pull/12").as_deref(),
            Some("https://phone.example/pr/o/r/12")
        );
        // No site, another host, or a page it does not have: no link.
        let none = Settings::parse("[web]\nurl = \"\"\n").unwrap();
        assert_eq!(none.web.link("https://github.com/o/r/pull/12"), None);
        let page = |url: &str| web.link(&format!("https://github.com/o/r{url}"));
        for (url, on_site) in [
            ("", "code/o/r"),
            (".git", "code/o/r"),
            ("/?tab=readme-ov-file#install", "code/o/r#install"),
            ("/tree/v1.2", "code/o/r?ref=v1.2"),
            ("/tree/main/a/b", "code/o/r?ref=main&path=a/b"),
            (
                "/blob/main/a%20b/c+d&e.rs?plain=1#L3-L9",
                "code/o/r?ref=main&path=a%20b/c%2Bd%26e.rs#L3-L9",
            ),
            ("/commits", "commits/o/r"),
            ("/commits/v1.2/", "commits/o/r?ref=v1.2"),
            ("/commits/main/a.rs", "commits/o/r?ref=main&path=a.rs"),
            ("/branches", "branches/o/r"),
            ("/pulls", "pr/o/r"),
            ("/issues", "issues/o/r"),
            ("/actions", "runs/o/r"),
            ("/releases", "releases/o/r"),
            ("/releases/tag/a/v1", "releases/o/r?tag=a/v1"),
        ] {
            let on_site = format!("https://detente.kominick.com/{on_site}");
            assert_eq!(page(url), Some(on_site), "{url}");
        }
        for url in [
            // The branch may be `fix/x`, and the site does not filter as GitHub does.
            "/blob/fix/x/a.rs",
            "/tree/fix/x",
            "/commits/fix/x",
            "/issues?q=is%3Aopen",
            "/pulls?q=is%3Aopen",
            "/actions?query=branch%3Amain",
            "/releases/latest",
            "/releases/tag",
            "/issues/new",
            "/wiki",
        ] {
            assert_eq!(page(url), None, "{url}");
        }
        for url in [
            "https://ghe.example.com/o/r/pull/12",
            "https://github.com/o/r/pull/",
            "https://github.com/o//pull/12",
            "https://github.com/o/r/pull/x",
            "https://github.com/o/r/commit",
            "https://github.com/o/r/compare",
            "https://github.com/o",
            "https://github.com/settings/tokens",
            "https://github.com/orgs/o/repositories",
        ] {
            assert_eq!(web.link(url), None, "{url}");
        }
    }

    #[test]
    fn the_sample_shows_every_option_and_changes_nothing_until_edited() {
        let defaults = Settings::default();
        // The empty `[keys.Diff]` table binds nothing.
        let untouched = |mut settings: Settings| {
            settings.keys.retain(|_, bindings| !bindings.is_empty());
            settings
        };
        assert_eq!(untouched(Settings::parse(SAMPLE).unwrap()), defaults);

        // With every option uncommented, the ones that have defaults are those defaults.
        let uncommented: String = SAMPLE
            .lines()
            .map(|line| format!("{}\n", line.strip_prefix("# ").unwrap_or(line)))
            .collect();
        let all = Settings::parse(&uncommented).unwrap();
        assert_eq!(
            Settings {
                colors: Colors::default(),
                keys: BTreeMap::new(),
                github: GitHub {
                    hosts: BTreeMap::new(),
                    ..all.github.clone()
                },
                tests: Tests {
                    repositories: BTreeMap::new(),
                    ..all.tests.clone()
                },
                lsp: Lsp {
                    servers: BTreeMap::new(),
                    settings: BTreeMap::new(),
                    ..all.lsp.clone()
                },
                tickets: BTreeMap::new(),
                ..all.clone()
            },
            defaults
        );

        // And every option is among them.
        let names = |value: &dyn Fn() -> serde_json::Value| {
            let value = value();
            value
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        };
        for key in names(&|| serde_json::to_value(&defaults).unwrap())
            .into_iter()
            .chain(names(&|| serde_json::to_value(&defaults.github).unwrap()))
            .chain(names(&|| serde_json::to_value(&defaults.diff).unwrap()))
        {
            // Each language's settings are a table of their own.
            let shown = SAMPLE.lines().any(|line| {
                line.starts_with(&format!("# {key} = "))
                    || line.starts_with(&format!("[{key}"))
                    || line.starts_with(&format!("# [github.{key}."))
            });
            assert!(shown, "`{key}` is not in the sample");
        }
        for palette in [&all.colors.light, &all.colors.dark] {
            assert_eq!(palette.theme_colors().count(), 8);
        }
        for kind in SYNTAX_KINDS {
            assert!(SAMPLE.contains(kind), "`{kind}` is not in the sample");
        }
    }

    #[test]
    fn the_docs_page_names_every_setting() {
        fn keys(value: &serde_json::Value, all: &mut Vec<String>) {
            for (key, value) in value.as_object().into_iter().flatten() {
                all.push(key.clone());
                keys(value, all);
            }
        }
        let page = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/src/settings.md");
        let page = std::fs::read_to_string(page).unwrap();
        let example = page.split("```toml\n").nth(1).unwrap();
        let example = example.split("```").next().unwrap();
        Settings::parse(example).unwrap();
        let mut all = Vec::new();
        keys(
            &serde_json::to_value(Settings::default()).unwrap(),
            &mut all,
        );
        keys(&serde_json::to_value(Host::default()).unwrap(), &mut all);
        let words: Vec<&str> = example
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .collect();
        for key in all {
            assert!(words.contains(&key.as_str()), "`{key}` is not in the docs");
        }
        for kind in SYNTAX_KINDS {
            assert!(
                page.contains(&format!("`{kind}`")),
                "`{kind}` is not in the docs"
            );
        }
    }

    #[test]
    fn missing_keys_have_defaults_and_unknown_keys_are_errors() {
        assert_eq!(Settings::parse("").unwrap(), Settings::default());
        let settings = Settings::parse("theme = \"dark\"\nraise = false\n").unwrap();
        assert_eq!(settings.theme, ThemeChoice::Dark);
        assert!(!settings.raise);
        assert!(settings.follow_agent);
        assert!(
            !Settings::parse("follow_agent = false")
                .unwrap()
                .follow_agent
        );
        assert!(settings.notify.agent && settings.notify.checks);
        let notify = Settings::parse("[notify]\nchecks = false").unwrap().notify;
        assert!(notify.agent && !notify.checks);
        assert!(!settings.relative_line_numbers);
        assert!(
            Settings::parse("relative_line_numbers = true")
                .unwrap()
                .relative_line_numbers
        );
        assert_eq!(
            Settings::parse("raise = true").unwrap().theme,
            ThemeChoice::System
        );
        let error = Settings::parse("rasie = false").unwrap_err();
        assert!(error.contains("rasie"), "{error}");
        assert!(Settings::parse("theme = \"blue\"").is_err());
    }

    #[test]
    fn server_settings_are_tables_read_as_json() {
        let text = "[lsp.settings.rust]\nrust-analyzer.check.command = \"clippy\"\n";
        let lsp = Settings::parse(text).unwrap().lsp;
        assert_eq!(
            lsp.settings["rust"],
            serde_json::json!({"rust-analyzer": {"check": {"command": "clippy"}}})
        );
        let error = Settings::parse("[lsp.settings.rsut]\n").unwrap_err();
        assert!(error.contains("unknown language `rsut`"), "{error}");
        let error = Settings::parse("[lsp.settings]\nrust = 1\n").unwrap_err();
        assert!(
            error.contains("lsp.settings.rust is not a table"),
            "{error}"
        );
    }

    #[test]
    fn a_server_not_to_be_offered_is_added_to_the_list() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[lsp]\nenabled = true # on\n").unwrap();
        for program in ["gopls", "pylsp", "gopls"] {
            write_choice(&path, &Choice::DontAsk(program.into())).unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[lsp]\nenabled = true # on\ndont_ask = [\"gopls\", \"pylsp\"]\n"
        );
        // A file started from the sample takes it too.
        std::fs::remove_file(&path).unwrap();
        write_choice(&path, &Choice::DontAsk("gopls".into())).unwrap();
        assert_eq!(Settings::load(&path).unwrap().lsp.dont_ask, ["gopls"]);
    }

    #[test]
    fn searches_are_kept_and_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let search = |text: &str| text.to_owned();
        let kept = || Settings::load(&path).unwrap().github.searches;
        // A file started from the sample takes one, in its place there.
        for text in ["org:acme label:\"help me\"", "is:merged", "is:merged"] {
            write_choice(&path, &Choice::KeepSearch(search(text))).unwrap();
        }
        assert_eq!(kept(), ["org:acme label:\"help me\"", "is:merged"]);
        write_choice(&path, &Choice::DropSearch(search("is:merged"))).unwrap();
        assert_eq!(kept(), ["org:acme label:\"help me\""]);
        let error = Settings::parse("[github]\nsearches = [\" \"]").unwrap_err();
        assert_eq!(error, "github.searches: a search is empty");

        // They are of no token.
        let github = Settings::load(&path).unwrap().github;
        assert!(github.same_tokens(&GitHub::default()));
        let of_env = Settings::parse("[github]\ntoken = \"env\"").unwrap().github;
        assert!(!of_env.same_tokens(&github));
    }

    #[test]
    fn key_bindings_are_written_by_context() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[keys.Diff]\nj = \"LineDown\" # mine\n").unwrap();
        let put = |context: &str, keys: &str, action: Option<&str>| {
            let (context, keys) = (context.to_owned(), keys.to_owned());
            let action = action.map(str::to_owned);
            let choice = Choice::Key {
                context,
                keys,
                action,
            };
            write_choice(&path, &choice).unwrap();
        };
        put("Diff", "j", Some("LineUp"));
        put("(Code && !Vim)", "<leader> f", Some(""));
        put("Diff", "k", None);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[keys.Diff]\nj = \"LineUp\" # mine\n\n\
             [keys.\"(Code && !Vim)\"]\n\"<leader> f\" = \"\"\n"
        );
        put("Diff", "j", None);
        assert!(Settings::load(&path).unwrap().keys["Diff"].is_empty());
    }

    #[test]
    fn colors_are_written_in_their_themes_tables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let put = |dark, color, value: Option<&str>| {
            let value = value.map(str::to_owned);
            write_choice(&path, &Choice::Color { dark, color, value })
        };
        let (focus, doc) = (Color::Theme("focus"), Color::Syntax("comment.doc"));
        put(true, focus, Some("#123")).unwrap();
        put(false, doc, Some("#456789")).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\nfocus = \"#123\"\n"), "{text}");
        assert!(text.contains("\n\"comment.doc\" = \"#456789\"\n"), "{text}");
        let colors = Settings::load(&path).unwrap().colors;
        assert_eq!(colors.dark.given(focus), Some("#123"));
        assert_eq!(colors.dark.given(doc), None);
        assert_eq!(colors.light.given(doc), Some("#456789"));
        assert_eq!(colors.light.given(focus), None);
        assert!(put(true, focus, Some("blue")).is_err());
        put(true, focus, None).unwrap();
        put(false, doc, None).unwrap();
        assert_eq!(Settings::load(&path).unwrap().colors, Colors::default());
    }

    #[test]
    fn a_servers_command_and_the_programs_offered_again_are_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "[lsp]\ndont_ask = [\"gopls\", \"pylsp\"]\n\n[lsp.servers]\nrust = [\"ra\"] # mine\n",
        )
        .unwrap();
        let words = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        write_choice(&path, &Choice::AskAgain("gopls".into())).unwrap();
        let rust = Choice::Server("rust".into(), Some(words(&["ra", "a b"])));
        write_choice(&path, &rust).unwrap();
        write_choice(&path, &Choice::Server("go".into(), Some(Vec::new()))).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[lsp]\ndont_ask = [\"pylsp\"]\n\n[lsp.servers]\nrust = [\"ra\", \"a b\"] # mine\ngo = []\n"
        );
        write_choice(&path, &Choice::Server("go".into(), None)).unwrap();
        let lsp = Settings::load(&path).unwrap().lsp;
        assert_eq!(lsp.servers.keys().collect::<Vec<_>>(), ["rust"]);
        let unknown = Choice::Server("rsut".into(), Some(words(&["ra"])));
        assert!(write_choice(&path, &unknown).is_err());
        assert_eq!(Settings::load(&path).unwrap().lsp, lsp);
    }

    #[test]
    fn a_servers_settings_are_read_and_written_with_their_comments() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let read = || std::fs::read_to_string(&path).unwrap();
        let put =
            |body: &str| write_choice(&path, &Choice::ServerSettings("rust".into(), body.into()));
        let text = "# over it\n[lsp.settings.rust] # beside\n# why\na.b = 1 # one\n\n\
                    [lsp.settings.rust.c]\nd = 2\n\n[[lsp.settings.rust.e]]\nf = 3\n\n\
                    # next\n[lsp.settings.go]\ng = 4\n";
        std::fs::write(&path, text).unwrap();
        let body = server_settings(text, "rust").unwrap();
        assert_eq!(body, "# why\na.b = 1 # one\n\n[c]\nd = 2\n\n[[e]]\nf = 3\n");
        put(&body).unwrap();
        assert_eq!(read(), text, "what was read changes nothing");

        put("# why not\na.b = 5\n[h.i]\nj = 6\n").unwrap();
        assert_eq!(
            read(),
            "# over it\n[lsp.settings.rust] # beside\n# why not\na.b = 5\n\
             [lsp.settings.rust.h.i]\nj = 6\n\n# next\n[lsp.settings.go]\ng = 4\n"
        );
        // One that is not toml, or would lose a comment, is not written.
        let was = read();
        for refused in ["a =", "a = 1\n# last\n", "# all\n"] {
            assert!(put(refused).is_err(), "{refused}");
        }
        assert_eq!(read(), was);
        put("\n").unwrap();
        assert_eq!(server_settings(&read(), "rust").unwrap(), "");
        assert_eq!(server_settings(&read(), "go").unwrap(), "g = 4\n");

        // In a file from the sample, and in ones that write it another way.
        std::fs::write(&path, SAMPLE).unwrap();
        put("a.b = 1\n").unwrap();
        assert!(read().contains("\n[lsp.settings.rust]\na.b = 1\n"));
        for other in [
            "[lsp]\nsettings = { rust = { a = 1, b = 2 }, go = { g = 4 } }\n",
            "[lsp]\nsettings.rust.a = 1\nsettings.rust.b = 2\nsettings.go.g = 4\n",
            "lsp.settings.rust.a = 1\nlsp.settings.rust.b = 2\nlsp.settings.go.g = 4\n",
        ] {
            std::fs::write(&path, other).unwrap();
            let body = server_settings(other, "rust").unwrap();
            assert_eq!(body, "a = 1\nb = 2\n", "{other}");
            put("# two\na = 2\n[c]\nd = 3\n").unwrap();
            let settings = Settings::load(&path).unwrap().lsp.settings;
            assert_eq!(settings["rust"], serde_json::json!({"a": 2, "c": {"d": 3}}));
            assert_eq!(settings["go"], serde_json::json!({"g": 4}), "{other}");
            put("").unwrap();
            let settings = Settings::load(&path).unwrap().lsp.settings;
            assert_eq!(settings.keys().collect::<Vec<_>>(), ["go"], "{other}");
        }
    }

    #[test]
    fn language_servers_are_read_and_their_languages_checked() {
        let lsp = Settings::parse("[lsp.servers]\nrust = [\"ra\", \"--x\"]\ngo = []\n")
            .unwrap()
            .lsp;
        assert!(lsp.enabled);
        assert_eq!(lsp.servers["rust"], ["ra", "--x"]);
        assert!(lsp.servers["go"].is_empty());
        assert!(
            !Settings::parse("[lsp]\nenabled = false")
                .unwrap()
                .lsp
                .enabled
        );
        let error = Settings::parse("[lsp.servers]\nrsut = []").unwrap_err();
        assert!(error.contains("unknown language `rsut`"), "{error}");
        assert!(error.contains("rust, go, python"), "{error}");
    }

    #[test]
    fn x11_is_used_on_gnome_while_raising_is_on() {
        let settings = |text| Settings::parse(text).unwrap();
        let auto = settings("");
        assert!(auto.uses_x11(true, true, "ubuntu:GNOME"));
        assert!(auto.uses_x11(true, true, "GNOME"));
        assert!(!auto.uses_x11(true, true, "KDE"));
        assert!(!auto.uses_x11(true, true, ""));
        assert!(!auto.uses_x11(true, false, "GNOME"));
        assert!(auto.uses_x11(false, true, "KDE"));
        assert!(!auto.uses_x11(false, false, "GNOME"));
        assert!(!settings("raise = false").uses_x11(true, true, "GNOME"));

        let wayland = settings("display = \"wayland\"");
        assert!(!wayland.uses_x11(true, true, "GNOME"));
        assert!(wayland.uses_x11(false, true, "GNOME"));
        let x11 = settings("display = \"x11\"");
        assert!(x11.uses_x11(true, true, "KDE"));
        assert!(!x11.uses_x11(true, false, "KDE"));
        assert!(Settings::parse("display = \"mir\"").is_err());
    }

    #[test]
    fn colors_are_checked() {
        let settings = Settings::parse(
            "[colors.dark]\nbackground = \"#101010\"\nfocus = \"#abc\"\n\
             [colors.dark.syntax]\nkeyword = \"#ff00ff80\"\n",
        )
        .unwrap();
        let dark = &settings.colors.dark;
        assert_eq!(
            dark.theme_colors().collect::<Vec<_>>(),
            [("background", "#101010"), ("focus", "#abc")]
        );
        assert_eq!(dark.syntax["keyword"], "#ff00ff80");
        assert_eq!(settings.colors.light, Palette::default());

        let error = |text| Settings::parse(text).unwrap_err();
        assert_eq!(
            error("[colors.light]\nadded = \"green\""),
            "colors.light: `added` is `green`, not a color like `#rrggbb`"
        );
        assert_eq!(
            error("[colors.dark.syntax]\nkeywrd = \"#fff\""),
            "colors.dark.syntax: unknown token kind `keywrd`"
        );
        assert!(error("[colors.dark.syntax]\nstring = \"#ffff\"").contains("`string`"));
        assert!(error("[colors.light]\nbackgruond = \"#fff\"").contains("backgruond"));
    }

    #[test]
    fn the_token_source_is_read() {
        let text = "[github]\ntoken = \"env\"\ntoken_env = \"GH_PAT\"\nread_ahead = false\navatars = false";
        assert_eq!(
            Settings::parse(text).unwrap().github,
            GitHub {
                token: TokenSource::Env,
                token_env: "GH_PAT".into(),
                read_ahead: false,
                avatars: false,
                searches: Vec::new(),
                hosts: BTreeMap::new(),
            }
        );
        let keychain = Settings::parse("[github]\ntoken = \"keychain\"")
            .unwrap()
            .github;
        assert_eq!(keychain.token, TokenSource::Keychain);
        assert_eq!(keychain.token_env, "GITHUB_TOKEN");
        assert!(Settings::parse("[github]\ntoken = \"file\"").is_err());

        let text = "[github.hosts.\"ghe.example.com\"]\ntoken = \"env\"\ntoken_env = \"GHE\"";
        let hosts = Settings::parse(text).unwrap().github.hosts;
        assert_eq!(hosts["ghe.example.com"].token_env.as_deref(), Some("GHE"));
        for bad in [
            "[github.hosts.\"github.com\"]",
            "[github.hosts.\"ghe.example.com/x\"]",
            "[github.hosts.\"me@ghe.example.com\"]",
            "[github.hosts.\"ghe.example.com\"]\ntoken = \"env\"",
            "[github.hosts.\"ghe.example.com\"]\nread_ahead = true",
        ] {
            assert!(Settings::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_missing_file_is_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert_eq!(Settings::load(&path).unwrap(), Settings::default());
        std::fs::write(&path, "theme = \"light\"").unwrap();
        assert_eq!(Settings::load(&path).unwrap().theme, ThemeChoice::Light);
        std::fs::write(&path, "theme = ").unwrap();
        let error = Settings::load(&path).unwrap_err();
        assert!(error.contains("line 1"), "{error}");
        assert!(!error.contains("config.toml"), "{error}");
    }
}
