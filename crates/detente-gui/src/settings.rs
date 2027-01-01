//! The app's settings (WORKSP-12), read from the settings file and read again when it changes.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use detente_core::settings::{Choice, Color, Colors, Palette, Settings, ThemeChoice};
use gpui::component::input::CursorBlink;
use gpui::component::theme::{Theme, ThemeConfig, ThemeMode, ThemeRegistry};
use gpui::{
    Action, App, Global, Hsla, KeyBinding, KeyBindingContextPredicate, NoAction, Window,
    WindowAppearance,
};

/// The settings in effect, the file they come from, and what in it could not be put in effect.
#[derive(Default)]
pub struct AppSettings {
    pub settings: Settings,
    pub path: Option<PathBuf>,
    /// Why the file could not be read, if it could not (the previous settings then stay).
    file_error: Option<String>,
    /// The key bindings that could not be made, and why.
    key_error: Option<String>,
    /// The fonts that are not installed.
    font_error: Option<String>,
    modified: Option<SystemTime>,
    /// Points added to both font sizes by zooming, until the app quits.
    zoom: i32,
    /// The theme or syntax colors shown while they are highlighted in the list of them.
    preview: Option<Choice>,
    /// The colors the themes were last given.
    colors: Option<Colors>,
    /// The theme's monospace family before the settings changed it.
    system_mono: Option<gpui::SharedString>,
    /// The key bindings before the settings changed any, and the settings' changes in effect
    /// with the leader they were made with.
    keys: Option<(Vec<KeyBinding>, (Keys, String))>,
}

type Keys = BTreeMap<String, BTreeMap<String, String>>;

impl Global for AppSettings {}

impl AppSettings {
    /// What in the settings could not be put in effect: the file not read, key bindings not
    /// made, fonts not installed.
    pub fn error(&self) -> Option<String> {
        let errors: Vec<&str> = [&self.file_error, &self.key_error, &self.font_error]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        (!errors.is_empty()).then(|| errors.join("; "))
    }

    /// Why the settings file could not be read, if it could not.
    pub(crate) fn file_error(&self) -> Option<&str> {
        self.file_error.as_deref()
    }
}

/// What in the settings could not be put in effect, if anything ([`AppSettings::error`]).
pub fn error(cx: &App) -> Option<String> {
    cx.try_global::<AppSettings>().and_then(AppSettings::error)
}

/// The settings in effect.
pub fn settings(cx: &App) -> Settings {
    cx.try_global::<AppSettings>()
        .map(|state| state.settings.clone())
        .unwrap_or_default()
}

/// How many columns apart tab stops are in code: the `tab_width` setting.
pub fn tab_width(cx: &App) -> usize {
    let width = (cx.try_global::<AppSettings>()).map(|state| state.settings.tab_width);
    usize::from(width.unwrap_or(detente_core::settings::TAB_WIDTH))
}

/// Puts `settings` in effect.
pub fn set(settings: Settings, cx: &mut App) {
    if let Some(servers) = crate::lsp::servers(cx) {
        servers.set_settings(settings.lsp.clone());
    }
    crate::links::set_tickets(&settings);
    let state = cx.default_global::<AppSettings>();
    let another_token = !state.settings.github.same_tokens(&settings.github);
    state.settings = settings;
    if another_token {
        crate::account::changed(cx);
    }
    apply_theme(None, cx);
    apply_keys(cx);
    cx.refresh_windows();
}

/// Binds keys as the settings say, over the bindings in place before they first changed any,
/// with `<leader>` standing for the setting `leader`. A binding that cannot be made is skipped,
/// and the reason is logged and kept in [`AppSettings::error`].
fn apply_keys(cx: &mut App) {
    let Settings { keys, leader, .. } = settings(cx);
    let state = cx.default_global::<AppSettings>();
    let defaults = match &state.keys {
        Some((_, (applied, with))) if *applied == keys && *with == leader => return,
        Some((defaults, _)) => defaults.clone(),
        None if keys.is_empty() => return,
        None => {
            let keymap = cx.key_bindings();
            let defaults: Vec<KeyBinding> = keymap.borrow().bindings().cloned().collect();
            defaults
        }
    };
    let mut bindings = Vec::new();
    let mut errors = Vec::new();
    let known = contexts(&defaults);
    for (context, keys) in &keys {
        if let Err(error) = check_context(context, &known) {
            errors.push(format!("keys.{context}: {error}"));
        }
        for (keystrokes, action) in keys {
            let typed = detente_core::settings::with_leader(keystrokes, &leader);
            match binding(context, &typed, action, cx) {
                Ok(binding) => bindings.push(binding),
                Err(error) => errors.push(format!("keys.{context}.\"{keystrokes}\": {error}")),
            }
        }
    }
    cx.clear_key_bindings();
    cx.bind_keys(defaults.iter().cloned());
    cx.bind_keys(bindings);
    let state = cx.default_global::<AppSettings>();
    state.keys = Some((defaults, (keys, leader)));
    state.key_error = (!errors.is_empty()).then(|| errors.join("; "));
    if let Some(error) = &state.key_error {
        log::error!("key bindings not made: {error}");
    }
}

/// The names in the key context `context`, e.g. `Code` and `Input` of `Code > Input`.
fn names(context: &str) -> impl Iterator<Item = &str> {
    context
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|name| !name.is_empty())
}

/// The names of the key contexts, those that `defaults` and the app's own bindings are in.
fn contexts(defaults: &[KeyBinding]) -> HashSet<String> {
    // Those without a default binding first.
    let own = ["global", crate::SETTINGS_CONTEXT];
    let mut known: HashSet<String> = own.map(str::to_owned).into();
    for binding in defaults {
        if let Some(context) = binding.predicate() {
            known.extend(names(&context.to_string()).map(str::to_owned));
        }
    }
    known
}

/// Whether the names in `context` are among those `known`: a binding in another never applies.
fn check_context(context: &str, known: &HashSet<String>) -> Result<(), String> {
    // One that compares, e.g. `mode == full`, has values in it too.
    match names(context).find(|name| !known.contains(*name)) {
        Some(name) if !context.contains('=') => Err(format!("there is no key context `{name}`")),
        _ => Ok(()),
    }
}

/// [`check_context`] of `context`, with the bindings in place.
pub(crate) fn is_context(context: &str, cx: &App) -> Result<(), String> {
    let state = cx.try_global::<AppSettings>();
    let known = match state.and_then(|state| state.keys.as_ref()) {
        Some((defaults, _)) => contexts(defaults),
        None => contexts(
            &cx.key_bindings()
                .borrow()
                .bindings()
                .cloned()
                .collect::<Vec<_>>(),
        ),
    };
    check_context(context, &known)
}

/// The binding of `keystrokes` to the action named `action` (in the `detente` namespace
/// unless it names one; none when empty) in key context `context` (any when `global`).
pub(crate) fn binding(
    context: &str,
    keystrokes: &str,
    action: &str,
    cx: &App,
) -> Result<KeyBinding, String> {
    let action: Box<dyn Action> = match action {
        "" => Box::new(NoAction),
        name if name.contains("::") => cx.build_action(name, None).map_err(|e| e.to_string())?,
        name => cx
            .build_action(&format!("detente::{name}"), None)
            .map_err(|e| e.to_string())?,
    };
    let context = match context {
        "global" => None,
        context => Some(Rc::new(
            KeyBindingContextPredicate::parse(context).map_err(|e| e.to_string())?,
        )),
    };
    KeyBinding::load(keystrokes, action, context, false, None, cx).map_err(|e| e.to_string())
}

/// Reads the settings file at `path` and puts it in effect. A file that cannot be read keeps
/// the settings in effect, and the error is logged and kept in [`AppSettings::error`].
pub fn load(path: PathBuf, cx: &mut App) {
    let modified = modified(&path);
    let loaded = Settings::load(&path);
    let state = cx.default_global::<AppSettings>();
    state.path = Some(path.clone());
    state.modified = modified;
    match loaded {
        Ok(settings) => {
            state.file_error = None;
            set(settings, cx);
        }
        Err(error) => {
            log::error!("settings not read: {}: {error}", path.display());
            state.file_error = Some(format!("the settings cannot be read: {error}"));
            cx.refresh_windows();
        }
    }
}

/// Reads the settings file again when it changed since it was last read. Returns whether it
/// did.
pub fn reload(cx: &mut App) -> bool {
    let state = cx.default_global::<AppSettings>();
    let Some(path) = state.path.clone() else {
        return false;
    };
    if modified(&path) == state.modified {
        return false;
    }
    load(path, cx);
    true
}

/// Reads the settings file at `path`, then again each time it changes, while the app runs.
pub fn watch(path: PathBuf, cx: &mut App) {
    load(path, cx);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            cx.update(reload);
        }
    })
    .detach();
}

fn modified(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Shows the theme or syntax colors `choice` would give, without writing it, or with `None`
/// those of the settings again. The settings stay as they are.
pub(crate) fn preview(choice: Option<Choice>, cx: &mut App) {
    let state = cx.default_global::<AppSettings>();
    if state.preview == choice {
        return;
    }
    state.preview = choice;
    apply_theme(None, cx);
    cx.refresh_windows();
}

/// The settings in effect, with what is being previewed over them.
fn shown(cx: &App) -> Settings {
    let mut settings = settings(cx);
    let preview = cx
        .try_global::<AppSettings>()
        .and_then(|s| s.preview.as_ref());
    match preview {
        Some(Choice::Theme(theme)) => settings.theme = *theme,
        Some(Choice::SyntaxScheme { dark, name }) => {
            let colors = match dark {
                true => &mut settings.colors.dark,
                false => &mut settings.colors.light,
            };
            colors.syntax_scheme = Some(name.clone());
        }
        _ => {}
    }
    settings
}

/// Shows the theme the settings choose: for [`ThemeChoice::System`], the appearance of `window`
/// (or the system's).
pub fn apply_theme(window: Option<&mut Window>, cx: &mut App) {
    let settings = shown(cx);
    let mode = match settings.theme {
        ThemeChoice::Light => ThemeMode::Light,
        ThemeChoice::Dark => ThemeMode::Dark,
        ThemeChoice::System => {
            let appearance = window
                .as_ref()
                .map(|w| w.appearance())
                .unwrap_or_else(|| cx.window_appearance());
            match appearance {
                WindowAppearance::Dark | WindowAppearance::VibrantDark => ThemeMode::Dark,
                WindowAppearance::Light | WindowAppearance::VibrantLight => ThemeMode::Light,
            }
        }
    };
    let colors = settings.colors;
    let state = cx.default_global::<AppSettings>();
    if state.colors.as_ref() != Some(&colors) {
        state.colors = Some(colors.clone());
        let registry = ThemeRegistry::global(cx);
        let light = themed(registry.default_light_theme(), &colors.light);
        let dark = themed(registry.default_dark_theme(), &colors.dark);
        let theme = Theme::global_mut(cx);
        theme.light_theme = light;
        theme.dark_theme = dark;
        Theme::change(mode, window, cx);
    } else if Theme::global(cx).mode != mode {
        Theme::change(mode, window, cx);
    }
    apply_fonts(cx);
}

/// How long a text cursor blinks with nothing typed.
const CURSOR_BLINKS: std::time::Duration = std::time::Duration::from_secs(10);

/// Sets the fonts the settings give (WORKSP-11): the code's family (the system's monospace one
/// when empty) and size, and the window's (the code's family when empty). A family that is not
/// installed is logged and kept in [`AppSettings::error`]; the text system then picks one.
fn apply_fonts(cx: &mut App) {
    let font = settings(cx).font;
    let zoom = cx.default_global::<AppSettings>().zoom;
    let system_mono = {
        let current = Theme::global(cx).mono_font_family.clone();
        cx.default_global::<AppSettings>()
            .system_mono
            .get_or_insert(current)
            .clone()
    };
    let missing: Vec<String> = [("family", &font.family), ("code_family", &font.code_family)]
        .into_iter()
        .filter(|(_, family)| !family.is_empty())
        .filter(|(_, family)| !cx.text_system().all_font_names().contains(family))
        .map(|(name, family)| format!("font.{name}: `{family}` is not installed"))
        .collect();
    let error = (!missing.is_empty()).then(|| missing.join("; "));
    if let Some(error) = &error {
        log::error!("{error}");
    }
    cx.default_global::<AppSettings>().font_error = error;
    let code: gpui::SharedString = match font.code_family.as_str() {
        "" => system_mono,
        family => family.to_string().into(),
    };
    let theme = Theme::global_mut(cx);
    theme.font_family = match font.family.as_str() {
        "" => code.clone(),
        family => family.to_string().into(),
    };
    theme.mono_font_family = code;
    theme.font_size = gpui::px(zoomed(font.size, zoom));
    theme.mono_font_size = gpui::px(zoomed(font.code_size, zoom));
    // Each blink draws the window.
    theme.cursor_blink = CursorBlink::default().with_idle_timeout(CURSOR_BLINKS);
    // Text views draw code with the kit's copy of these.
    Theme::sync_base(cx);
}

/// Writes `choice` to the settings file and puts it in effect. Choosing a size ends the zoom,
/// so the text has the size chosen.
pub fn choose(choice: &Choice, cx: &mut App) -> Result<(), String> {
    let state = cx.default_global::<AppSettings>();
    let path = (state.path.clone())
        .ok_or("there is no settings file: neither XDG_CONFIG_HOME nor HOME is set")?;
    detente_core::settings::write_choice(&path, choice)?;
    if matches!(choice, Choice::Size(_) | Choice::CodeSize(_)) {
        state.zoom = 0;
    }
    load(path, cx);
    Ok(())
}

/// The smallest and largest font sizes zooming gives.
const ZOOMED: (u16, u16) = (6, 72);

/// `size` with `zoom` points added, kept within [`ZOOMED`].
fn zoomed(size: u16, zoom: i32) -> f32 {
    let size = (i32::from(size) + zoom).clamp(i32::from(ZOOMED.0), i32::from(ZOOMED.1));
    f32::from(u16::try_from(size).unwrap_or(ZOOMED.0))
}

/// Makes the text `by` points larger (smaller when negative) in every window, or the
/// settings' sizes again when `None`. Stops once either size reaches [`ZOOMED`]'s bounds.
pub fn zoom(by: Option<i32>, cx: &mut App) {
    let font = settings(cx).font;
    let state = cx.default_global::<AppSettings>();
    state.zoom = match by {
        None => 0,
        Some(by) => {
            let smallest = i32::from(font.size.min(font.code_size));
            let largest = i32::from(font.size.max(font.code_size));
            let (low, high) = (
                i32::from(ZOOMED.0) - smallest,
                i32::from(ZOOMED.1) - largest,
            );
            (state.zoom + by).clamp(low.min(0), high.max(0))
        }
    };
    apply_fonts(cx);
    cx.refresh_windows();
}

/// The dark theme, else the light one, with the colors the settings give.
pub(crate) fn theme_of(dark: bool, cx: &App) -> Theme {
    let mut theme = Theme::global(cx).clone();
    let config = match dark {
        true => theme.dark_theme.clone(),
        false => theme.light_theme.clone(),
    };
    theme.apply_config(&config);
    theme
}

/// The color `theme` has for `color`: none for a token kind shown as other text is.
pub(crate) fn color_in(theme: &Theme, color: Color) -> Option<Hsla> {
    Some(match color {
        Color::Syntax(kind) => return theme.highlight_theme.style(kind)?.color,
        Color::Theme("foreground") => theme.foreground,
        Color::Theme("focus") => theme.primary,
        Color::Theme("info") => theme.info,
        Color::Theme("warning") => theme.warning,
        Color::Theme("error") => theme.danger,
        Color::Theme("added") => theme.success,
        Color::Theme("removed") => theme.red,
        Color::Theme(_) => theme.background,
    })
}

/// The background of what is over other things (menus, hovers, pickers) in a dark theme with
/// `background`: a little lighter, as a shadow does not show there.
fn raised(background: &str) -> Option<String> {
    let color = gpui::Rgba::try_from(background).ok()?;
    let [r, g, b] = [color.r, color.g, color.b].map(|c| ((c + (1. - c) * 0.05) * 255.).round());
    Some(format!("#{:02x}{:02x}{:02x}", r as u8, g as u8, b as u8))
}

/// The color of comments in the light theme: gray, as in the dark one. The theme's own is a blue
/// brighter than the code and close to that of its keywords.
const LIGHT_COMMENT: &str = "#6a737d";

/// The colors of the light theme for what is good, bad, or to be seen, dark enough to read text in: the
/// theme's own are for fills. [`crate::chrome::tint`] makes fills of these.
const LIGHT_STATUS: [(&str, &str); 7] = [
    ("info.background", "#0e7490"),
    ("warning.background", "#946200"),
    ("danger.background", "#d1242f"),
    ("success.background", "#15803d"),
    ("base.red", "#d1242f"),
    ("base.green", "#15803d"),
    ("base.yellow", "#946200"),
];

/// `config` with the colors of `palette` in place of its own.
fn themed(config: &Rc<ThemeConfig>, palette: &Palette) -> Rc<ThemeConfig> {
    let mut value = match serde_json::to_value(&**config) {
        Ok(value) => value,
        Err(error) => {
            log::error!("colors not applied: {error}");
            return config.clone();
        }
    };
    if config.mode.is_dark() {
        // The theme's own is too dark to read on a table's head: without it it is that of muted text.
        value["colors"]["table.head.foreground"] = serde_json::Value::Null;
    } else {
        for (key, color) in LIGHT_STATUS {
            value["colors"][key] = color.into();
        }
    }
    for (name, color) in palette.theme_colors() {
        let key = match name {
            "focus" => "primary.background",
            "info" => "info.background",
            "warning" => "warning.background",
            "error" => "danger.background",
            "added" => "success.background",
            "removed" => "base.red",
            other => other,
        };
        value["colors"][key] = color.into();
    }
    if config.mode.is_dark() {
        // The theme's own background is of a named color.
        let background = palette.background.as_deref().unwrap_or("#0a0a0a");
        value["colors"]["popover.background"] = raised(background).into();
    } else {
        for kind in ["comment", "comment.doc"] {
            value["highlight"]["syntax"][kind]["color"] = LIGHT_COMMENT.into();
        }
    }
    for (kind, color) in &palette.syntax_colors() {
        let style = &mut value["highlight"]["syntax"][kind.as_str()];
        if !style.is_object() {
            *style = serde_json::json!({});
        }
        style["color"] = color.as_str().into();
    }
    match serde_json::from_value(value) {
        Ok(config) => Rc::new(config),
        Err(error) => {
            log::error!("colors not applied: {error}");
            config.clone()
        }
    }
}
