//! The settings file (WORKSP-12): `$XDG_CONFIG_HOME/detente/config.toml`, or
//! `~/.config/detente/config.toml` without it, or the file `DETENTE_CONFIG` names.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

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

/// The settings. A key missing from the file has its default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub theme: ThemeChoice,
    /// Whether the agent may bring a window to the foreground (WORKSP-7). When not, the window
    /// asks for attention instead.
    pub raise: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: ThemeChoice::System,
            raise: true,
        }
    }
}

impl Settings {
    /// Reads settings from TOML `text`.
    pub fn parse(text: &str) -> Result<Settings, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    /// Reads the settings file at `path`; the defaults when there is none.
    pub fn load(path: &Path) -> Result<Settings, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Settings::parse(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_keys_have_defaults_and_unknown_keys_are_errors() {
        assert_eq!(Settings::parse("").unwrap(), Settings::default());
        let settings = Settings::parse("theme = \"dark\"\nraise = false\n").unwrap();
        assert_eq!(settings.theme, ThemeChoice::Dark);
        assert!(!settings.raise);
        assert_eq!(
            Settings::parse("raise = true").unwrap().theme,
            ThemeChoice::System
        );
        let error = Settings::parse("rasie = false").unwrap_err();
        assert!(error.contains("rasie"), "{error}");
        assert!(Settings::parse("theme = \"blue\"").is_err());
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
        assert!(error.starts_with(&path.display().to_string()), "{error}");
    }
}
