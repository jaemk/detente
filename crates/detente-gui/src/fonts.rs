//! Choosing the fonts in the app (WORKSP-11): the installed families, or the sizes, listed in
//! the palette. The choice is written to the settings file.

use detente_core::settings::{Font, FontChoice};
use gpui::{App, Context, Window};

use crate::palette::Entry;
use crate::workspace::Workspace;

/// Set a font setting in the settings file: a choice in the palette.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct SetFont {
    pub choice: FontChoice,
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
fn entry(title: String, choice: FontChoice, in_use: bool) -> Entry {
    let font = match &choice {
        FontChoice::Family(family) | FontChoice::CodeFamily(family) if !family.is_empty() => {
            Some(family.clone().into())
        }
        _ => None,
    };
    Entry {
        action: Box::new(SetFont { choice }),
        title,
        doc: None,
        keys: in_use.then(|| "in use".to_owned()),
        recent: false,
        font,
    }
}

impl Workspace {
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
            true => FontChoice::CodeFamily(family),
            false => FontChoice::Family(family),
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
                    true => FontChoice::CodeSize(size),
                    false => FontChoice::Size(size),
                };
                entry(title, choice, size == current)
            })
            .collect();
        self.palette_show(entries, placeholder, "no size matches", window, cx);
        self.palette_choose_in_use(cx);
    }

    /// Highlights the entry in effect, so the keys move from it.
    fn palette_choose_in_use(&mut self, cx: &mut Context<Self>) {
        if let Some(palette) = self.palette.as_mut()
            && let Some(at) = palette.entries.iter().position(|e| e.keys.is_some())
        {
            palette.highlight(at);
            cx.notify();
        }
    }
}
