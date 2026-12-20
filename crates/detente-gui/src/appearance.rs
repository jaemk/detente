//! Choosing the theme, the syntax colors, and the fonts in the app (WORKSP-11), listed in the
//! palette. The choice is written to the settings file.

use detente_core::settings::schemes::{SCHEMES, Scheme};
use detente_core::settings::{Choice, Font, ThemeChoice};
use gpui::component::theme::Theme;
use gpui::{App, Context, Window};

use crate::palette::Entry;
use crate::workspace::Workspace;

/// Write a setting to the settings file: a choice in the palette.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct SetSetting {
    pub choice: Choice,
}

/// The sizes listed, in pixels; the settings file takes others.
const SIZES: std::ops::RangeInclusive<u16> = 8..=32;

/// The installed font families, by name, without those the system hides (a leading dot).
fn families(cx: &App) -> Vec<String> {
    let mut names = cx.text_system().all_font_names();
    names.retain(|name| !name.is_empty() && !name.starts_with('.'));
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

/// An entry setting `choice`, marked when it is the one in effect.
fn entry(title: String, choice: Choice, in_use: bool) -> Entry {
    let font = match &choice {
        Choice::Family(family) | Choice::CodeFamily(family) if !family.is_empty() => {
            Some(family.clone().into())
        }
        _ => None,
    };
    Entry {
        action: Box::new(SetSetting { choice }),
        title,
        doc: None,
        keys: in_use.then(|| "in use".to_owned()),
        recent: false,
        font,
    }
}

impl Workspace {
    /// Lists the themes: the system's, light, and dark.
    pub fn choose_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = crate::settings::settings(cx).theme;
        let entries = [
            (ThemeChoice::System, "System (default)"),
            (ThemeChoice::Light, "Light"),
            (ThemeChoice::Dark, "Dark"),
        ]
        .map(|(theme, title)| entry(title.into(), Choice::Theme(theme), theme == current))
        .into();
        self.palette_show(entries, "The theme", "no theme matches", window, cx);
        self.palette_choose_in_use(cx);
        self.palette_previews(cx);
    }

    /// Lists the syntax color schemes for the theme shown, light or dark: its own colors
    /// first, then the schemes made for its background, then the others.
    pub fn choose_syntax_scheme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dark = Theme::global(cx).mode.is_dark();
        let colors = crate::settings::settings(cx).colors;
        let (colors, placeholder) = match dark {
            true => (colors.dark, "The dark theme's syntax colors"),
            false => (colors.light, "The light theme's syntax colors"),
        };
        let current = colors.syntax_scheme.unwrap_or("default".into());
        let scheme = |name: &str, title: &str| {
            let choice = Choice::SyntaxScheme {
                dark,
                name: name.into(),
            };
            entry(title.into(), choice, name == current)
        };
        let (own, others): (Vec<&Scheme>, Vec<&Scheme>) =
            SCHEMES.iter().partition(|s| s.dark == dark);
        let others = others.into_iter().map(|s| Entry {
            doc: Some(match s.dark {
                true => "Made for a dark background".into(),
                false => "Made for a light background".into(),
            }),
            ..scheme(s.name, s.name)
        });
        let entries = std::iter::once(scheme("default", "Default (the theme's own)"))
            .chain(own.into_iter().map(|s| scheme(s.name, s.name)))
            .chain(others)
            .collect();
        self.palette_show(entries, placeholder, "no scheme matches", window, cx);
        self.palette_choose_in_use(cx);
        self.palette_previews(cx);
    }

    /// Lists the installed font families, the default first, for the code (`code`) or the
    /// window.
    pub fn choose_font(&mut self, code: bool, window: &mut Window, cx: &mut Context<Self>) {
        let font = crate::settings::settings(cx).font;
        let (current, default, placeholder) = match code {
            true => (
                font.code_family,
                "Default (the system's monospace font)",
                "The code's font",
            ),
            false => (
                font.family,
                "Default (the code's font)",
                "The window's font",
            ),
        };
        let choice = |family: String| match code {
            true => Choice::CodeFamily(family),
            false => Choice::Family(family),
        };
        let default = entry(default.into(), choice(String::new()), current.is_empty());
        let families = families(cx).into_iter().map(|family| {
            let in_use = family == current;
            entry(family.clone(), choice(family), in_use)
        });
        let entries = std::iter::once(default).chain(families).collect();
        self.palette_show(
            entries,
            placeholder,
            "no installed font matches",
            window,
            cx,
        );
        self.palette_choose_in_use(cx);
    }

    /// Lists the text sizes for the code (`code`) or the window.
    pub fn choose_font_size(&mut self, code: bool, window: &mut Window, cx: &mut Context<Self>) {
        let font = crate::settings::settings(cx).font;
        let defaults = Font::default();
        let (current, default, placeholder) = match code {
            true => (font.code_size, defaults.code_size, "The code's text size"),
            false => (font.size, defaults.size, "The window's text size"),
        };
        let entries = SIZES
            .map(|size| {
                let title = match size == default {
                    true => format!("{size} (default)"),
                    false => size.to_string(),
                };
                let choice = match code {
                    true => Choice::CodeSize(size),
                    false => Choice::Size(size),
                };
                entry(title, choice, size == current)
            })
            .collect();
        self.palette_show(entries, placeholder, "no size matches", window, cx);
        self.palette_choose_in_use(cx);
    }

    /// Highlights the entry in effect, so the keys move from it.
    pub(crate) fn palette_choose_in_use(&mut self, cx: &mut Context<Self>) {
        if let Some(palette) = self.palette.as_mut()
            && let Some(at) = palette.entries.iter().position(|e| e.keys.is_some())
        {
            palette.highlight(at);
            cx.notify();
        }
    }
}
