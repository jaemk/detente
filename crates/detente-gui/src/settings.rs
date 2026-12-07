//! The app's settings (WORKSP-12), read from the settings file and read again when it changes.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use detente_core::settings::{Colors, Palette, Settings, ThemeChoice};
use gpui::component::theme::{Theme, ThemeConfig, ThemeMode, ThemeRegistry};
use gpui::{App, Global, Window, WindowAppearance};

/// The settings in effect, the file they come from, and why it could not be read, if it could
/// not (the previous settings then stay).
#[derive(Default)]
pub struct AppSettings {
    pub settings: Settings,
    pub path: Option<PathBuf>,
    pub error: Option<String>,
    modified: Option<SystemTime>,
    /// The colors the themes were last given.
    colors: Option<Colors>,
}

impl Global for AppSettings {}

/// The settings in effect.
pub fn settings(cx: &App) -> Settings {
    cx.try_global::<AppSettings>()
        .map(|state| state.settings.clone())
        .unwrap_or_default()
}

/// Puts `settings` in effect.
pub fn set(settings: Settings, cx: &mut App) {
    cx.default_global::<AppSettings>().settings = settings;
    apply_theme(None, cx);
    cx.refresh_windows();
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
            state.error = None;
            set(settings, cx);
        }
        Err(error) => {
            log::error!("settings not read: {error}");
            state.error = Some(error);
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
    for (kind, color) in &palette.syntax {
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
