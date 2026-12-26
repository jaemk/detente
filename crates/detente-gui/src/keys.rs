//! The default key bindings as a reference: the docs' key page (`docs/src/keys.md`, which a
//! test keeps current) and `detente config keys` (WORKSP-12).

use std::collections::HashSet;

use gpui::{App, KeyBinding, OperatingSystem};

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

/// A binding of the keys, as the settings tab lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Bound {
    /// The context it is in, as [`Row::context`].
    pub context: String,
    /// As the settings file or the default writes them: empty for an action without any.
    pub keys: String,
    /// As [`Row::action`]: empty when the file removes what the keys do.
    pub action: String,
    /// Whether it is the settings file's.
    pub own: bool,
}

/// The settings file's bindings, then the defaults it leaves, then the actions without keys.
pub(crate) fn bound(cx: &App) -> Vec<Bound> {
    let os = cx.platform_info().os;
    let settings = crate::settings::settings(cx);
    let of = |binding: &KeyBinding| {
        let context = binding.predicate().map(|context| context.to_string());
        (
            context.unwrap_or_else(|| "global".to_owned()),
            keys_of(binding, os),
        )
    };
    let mut rows = Vec::new();
    let mut changed = Vec::new();
    for (context, bindings) in &settings.keys {
        for (keys, action) in bindings {
            let typed = detente_core::settings::with_leader(keys, &settings.leader);
            let binding = crate::settings::binding(context, &typed, action, cx);
            changed.extend(binding.ok().as_ref().map(of));
            rows.push(Bound {
                context: context.clone(),
                keys: keys.clone(),
                action: action.clone(),
                own: true,
            });
        }
    }
    for binding in crate::key_bindings_for(os == OperatingSystem::Mac) {
        let at = of(&binding);
        if changed.contains(&at) {
            continue;
        }
        let (context, keys) = at;
        rows.push(Bound {
            context,
            keys,
            action: name_of(binding.action().name()).to_owned(),
            own: false,
        });
    }
    let has: HashSet<String> = rows.iter().map(|r| r.action.clone()).collect();
    rows.extend(without_keys(&has).into_iter().map(|action| Bound {
        context: crate::WORKSPACE_CONTEXT.to_owned(),
        keys: String::new(),
        action,
        own: false,
    }));
    rows
}

/// The actions that keys can be given and that are not among those that `has` some, by name.
fn without_keys(has: &HashSet<String>) -> Vec<String> {
    let mut without: Vec<String> = gpui::generate_list_of_all_registered_actions()
        .filter(|action| action.name.starts_with("detente::") || action.name.starts_with("vim::"))
        // One that acts on something it is given has no keys.
        .filter(|action| (action.build)(serde_json::json!({})).is_ok())
        .map(|action| name_of(action.name).to_owned())
        .filter(|name| !has.contains(name))
        .collect();
    without.sort();
    without
}

/// An action's name as the settings file has it.
fn name_of(action: &str) -> &str {
    action.strip_prefix("detente::").unwrap_or(action)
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
            Row {
                context: mac.predicate().map_or("global".into(), |p| p.to_string()),
                keys,
                action: name_of(mac.action().name()).to_owned(),
            }
        })
        .collect()
}

/// The reference as the docs' key page: a table per context, in the order the contexts first
/// appear, with each action's first sentence from `docs` (its documentation by action name),
/// then one of the actions without keys.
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
         [settings](settings.md#key-bindings) change them. The actions [without \
         keys](#without-keys) are last.\n",
    );
    let does = |action: &str| {
        let name = match action.contains("::") {
            true => action.to_owned(),
            false => format!("detente::{action}"),
        };
        let does = docs(&name).or_else(|| of_a_box(&name).map(str::to_owned));
        does.unwrap_or_default().replace('|', "\\|")
    };
    for context in contexts {
        out.push_str(&format!(
            "\n## `{context}`\n\n| Keys | Action | Does |\n|------|--------|------|\n"
        ));
        for row in rows.iter().filter(|r| r.context == context) {
            out.push_str(&format!(
                "| {} | `{}` | {} |\n",
                code(&row.keys.replace('|', "\\|")),
                row.action,
                does(&row.action)
            ));
        }
    }
    out.push_str(
        "\n## Without keys\n\nThese are in the menus or the command palette, and can be given \
         keys.\n\n| Action | Does |\n|--------|------|\n",
    );
    let has = rows.into_iter().map(|row| row.action).collect();
    for action in without_keys(&has) {
        out.push_str(&format!("| `{action}` | {} |\n", does(&action)));
    }
    out
}

/// `keys` as Markdown code, also one with a backtick.
fn code(keys: &str) -> String {
    match keys.contains('`') {
        true => format!("`` {keys} ``"),
        false => format!("`{keys}`"),
    }
}

/// What an action of the text boxes and the editor, which are the kit's and say nothing of
/// themselves, does.
fn of_a_box(action: &str) -> Option<&'static str> {
    Some(match action {
        "input::GoToDefinition" => "Go to the definition of the name at the cursor.",
        "input::ShowHover" => "Show the type and the documentation of the name at the cursor.",
        "input::Replace" => "Find and replace in the shown file.",
        "input::Backspace" => "Delete the character before the cursor.",
        "input::DeleteToBeginningOfLine" => "Delete the line before the cursor.",
        "input::DeleteToPreviousWordStart" => "Delete the word before the cursor.",
        _ => return None,
    })
}

/// The reference on this platform as text, a binding a line: context, keys, and action, in
/// columns. The actions without keys are last, with `-` for both.
pub fn text() -> String {
    let mac = cfg!(target_os = "macos");
    let os = if mac {
        OperatingSystem::Mac
    } else {
        OperatingSystem::Linux
    };
    let mut rows: Vec<(String, String, String)> = crate::key_bindings_for(mac)
        .iter()
        .map(|b| {
            (
                b.predicate().map_or("global".into(), |p| p.to_string()),
                keys_of(b, os),
                name_of(b.action().name()).to_owned(),
            )
        })
        .collect();
    let has = rows.iter().map(|row| row.2.clone()).collect();
    let without = without_keys(&has).into_iter();
    rows.extend(without.map(|action| ("-".into(), "-".into(), action)));
    let width = |f: fn(&(String, String, String)) -> usize| rows.iter().map(f).max().unwrap_or(0);
    let (context, keys) = (width(|r| r.0.len()), width(|r| r.1.len()));
    rows.iter()
        .map(|(c, k, a)| format!("{c:context$}  {k:keys$}  {a}\n"))
        .collect()
}
