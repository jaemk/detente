//! The app's settings (WORKSP-12), read from the settings file and read again when it changes.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use detente_core::settings::{Colors, Palette, Settings, ThemeChoice};
use gpui::component::theme::{Theme, ThemeConfig, ThemeMode, ThemeRegistry};
use gpui::{
    Action, App, Global, KeyBinding, KeyBindingContextPredicate, NoAction, Window, WindowAppearance,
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

/// Puts `settings` in effect.
pub fn set(settings: Settings, cx: &mut App) {
    if let Some(servers) = crate::lsp::servers(cx) {
        servers.set_settings(settings.lsp.clone());
    }
    cx.default_global::<AppSettings>().settings = settings;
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
    for (context, keys) in &keys {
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

/// The binding of `keystrokes` to the action named `action` (in the `detente` namespace
/// unless it names one; none when empty) in key context `context` (any when `global`).
fn binding(context: &str, keystrokes: &str, action: &str, cx: &App) -> Result<KeyBinding, String> {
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
    state.path = Some(path);
    state.modified = modified;
    match loaded {
        Ok(settings) => {
            state.file_error = None;
            set(settings, cx);
        }
        Err(error) => {
            log::error!("settings not read: {error}");
            state.file_error = Some(error);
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

/// Shows the theme the settings choose: for [`ThemeChoice::System`], the appearance of `window`
/// (or the system's).
pub fn apply_theme(window: Option<&mut Window>, cx: &mut App) {
    let mode = match settings(cx).theme {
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
    let colors = settings(cx).colors;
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

/// Sets the fonts the settings give (WORKSP-11): the code's family (the system's monospace one
/// when empty) and size, and the window's (the code's family when empty). A family that is not
/// installed is logged and kept in [`AppSettings::error`]; the text system then picks one.
fn apply_fonts(cx: &mut App) {
    let font = settings(cx).font;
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
    theme.font_size = gpui::px(f32::from(font.size));
    theme.mono_font_size = gpui::px(f32::from(font.code_size));
}

/// `config` with the colors of `palette` in place of its own.
fn themed(config: &Rc<ThemeConfig>, palette: &Palette) -> Rc<ThemeConfig> {
    if *palette == Palette::default() {
        return config.clone();
    }
    let mut value = match serde_json::to_value(&**config) {
        Ok(value) => value,
        Err(error) => {
            log::error!("colors not applied: {error}");
            return config.clone();
        }
    };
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
