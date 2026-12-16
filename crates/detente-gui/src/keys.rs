//! The default key bindings as a reference: the docs' key page (`docs/src/keys.md`, which a
//! test keeps current) and `detente config keys` (WORKSP-12).

use gpui::{KeyBinding, OperatingSystem};

/// One default binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The key context it applies in, as the keymap writes it; `global` for any.
    pub context: String,
    /// Its keys on both platforms: `secondary-` for Cmd on macOS and Ctrl elsewhere, else the
    /// macOS keys, then the others after `/` when they differ otherwise.
    pub keys: String,
    /// The action's name, without the `detente::` namespace.
    pub action: String,
}

fn keys_of(binding: &KeyBinding, os: OperatingSystem) -> String {
    binding
        .keystrokes()
        .iter()
        .map(|k| k.unparse(os))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every default binding, in the keymap's order.
pub fn reference() -> Vec<Row> {
    let mac = crate::key_bindings_for(true);
    let other = crate::key_bindings_for(false);
    debug_assert_eq!(mac.len(), other.len(), "the same bindings on each platform");
    mac.iter()
        .zip(&other)
        .map(|(mac, other)| {
            let (on_mac, elsewhere) = (
                keys_of(mac, OperatingSystem::Mac),
                keys_of(other, OperatingSystem::Linux),
            );
            let secondary = on_mac.replace("cmd-", "secondary-");
            let keys = if on_mac == elsewhere {
                on_mac
            } else if secondary == elsewhere.replace("ctrl-", "secondary-") {
                secondary
            } else {
                format!("{on_mac} / {elsewhere}")
            };
            let name = mac.action().name();
            Row {
                context: mac.predicate().map_or("global".into(), |p| p.to_string()),
                keys,
                action: name.strip_prefix("detente::").unwrap_or(name).to_owned(),
            }
        })
        .collect()
}

/// The reference as the docs' key page: a table per context, in the order the contexts first
/// appear, with each action's first sentence from `docs` (its documentation by action name).
pub fn markdown(docs: impl Fn(&str) -> Option<String>) -> String {
    let rows = reference();
    let mut contexts: Vec<&str> = Vec::new();
    for row in &rows {
        if !contexts.contains(&row.context.as_str()) {
            contexts.push(&row.context);
        }
    }
    let mut out = String::from(
        "# Key bindings\n\n\
         <!-- Written by `DETENTE_BLESS=1 cargo test -p detente-gui --test keys`; edit \
         `key_bindings_for` in crates/detente-gui/src/lib.rs and vim's in vim.rs instead. -->\n\n\
         Every default binding, by the key context it applies in. `secondary` is Cmd on macOS \
         and Ctrl elsewhere; `A / B` is A on macOS and B elsewhere. The \
         [command palette](views.md#command-palette) shows the keys in effect, and \
         [settings](settings.md#key-bindings) change them.\n",
    );
    for context in contexts {
        out.push_str(&format!(
            "\n## `{context}`\n\n| Keys | Action | Does |\n|------|--------|------|\n"
        ));
        for row in rows.iter().filter(|r| r.context == context) {
            let name = match row.action.contains("::") {
                true => row.action.clone(),
                false => format!("detente::{}", row.action),
            };
            let does = docs(&name).unwrap_or_default().replace('|', "\\|");
            out.push_str(&format!(
                "| `{}` | `{}` | {does} |\n",
                row.keys.replace('|', "\\|"),
                row.action
            ));
        }
    }
    out
}

/// The reference on this platform as text, a binding a line: context, keys, and action, in
/// columns.
pub fn text() -> String {
    let mac = cfg!(target_os = "macos");
    let os = if mac {
        OperatingSystem::Mac
    } else {
        OperatingSystem::Linux
    };
    let rows: Vec<(String, String, String)> = crate::key_bindings_for(mac)
        .iter()
        .map(|b| {
            let name = b.action().name();
            (
                b.predicate().map_or("global".into(), |p| p.to_string()),
                keys_of(b, os),
                name.strip_prefix("detente::").unwrap_or(name).to_owned(),
            )
        })
        .collect();
    let width = |f: fn(&(String, String, String)) -> usize| rows.iter().map(f).max().unwrap_or(0);
    let (context, keys) = (width(|r| r.0.len()), width(|r| r.1.len()));
    rows.iter()
        .map(|(c, k, a)| format!("{c:context$}  {k:keys$}  {a}\n"))
        .collect()
}
