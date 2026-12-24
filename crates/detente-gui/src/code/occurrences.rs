//! The other places of the name at the cursor, filled in the shown file (NAVIGA-6).

use std::ops::Range;
use std::time::Duration;

use gpui::component::ActiveTheme;
use gpui::component::input::{RangeDecoration, RangeDecorationStyle};
use gpui::{App, AppContext as _, Context, Hsla, Task};

use super::{CodeView, word_matches};

/// How long the cursor rests on a name before its places are filled.
const REST: Duration = Duration::from_millis(200);

/// The largest text looked through, in bytes.
pub(crate) const MOST: usize = 2 << 20;

/// Words that are no name in the languages most code is in: each is in too many places to say
/// anything.
const KEYWORDS: &[&str] = &[
    "and",
    "as",
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "def",
    "default",
    "defer",
    "do",
    "elif",
    "else",
    "end",
    "enum",
    "export",
    "extends",
    "false",
    "final",
    "finally",
    "fn",
    "for",
    "from",
    "func",
    "function",
    "go",
    "if",
    "impl",
    "import",
    "in",
    "interface",
    "is",
    "let",
    "match",
    "mod",
    "mut",
    "new",
    "nil",
    "None",
    "not",
    "null",
    "or",
    "package",
    "pass",
    "private",
    "protected",
    "pub",
    "public",
    "raise",
    "range",
    "return",
    "select",
    "static",
    "struct",
    "switch",
    "then",
    "throw",
    "trait",
    "true",
    "True",
    "False",
    "try",
    "type",
    "undefined",
    "use",
    "val",
    "var",
    "void",
    "where",
    "while",
    "with",
    "yield",
];

/// Whether the places of `word`, an identifier, are worth showing: it is no keyword.
pub(crate) fn is_name(word: &str) -> bool {
    !KEYWORDS.contains(&word)
}

/// The fill of a name's places.
pub(crate) fn fill(cx: &App) -> Hsla {
    cx.theme().foreground.opacity(0.12)
}

/// What is filled.
pub(super) struct Occurrences {
    /// The name at the cursor when last drawn, none on a keyword or no word.
    name: Option<String>,
    /// Whether the text changed since its places were found.
    stale: bool,
    finding: Task<()>,
}

impl Default for Occurrences {
    fn default() -> Self {
        Occurrences {
            name: None,
            stale: false,
            finding: Task::ready(()),
        }
    }
}

impl CodeView {
    /// Notes that the text changed.
    pub(crate) fn occurrences_edited(&mut self) {
        self.occurrences.stale = true;
    }

    /// Fills the places of the name at the cursor once it rests there. Called as the view renders.
    pub(super) fn mark_occurrences(&mut self, cx: &mut Context<Self>) {
        let name = (self.word_at_cursor(cx)).filter(|name| is_name(name));
        let stale = std::mem::take(&mut self.occurrences.stale);
        if name == self.occurrences.name && !stale {
            return;
        }
        if name != self.occurrences.name {
            self.decorations.occurrences.set(Vec::new(), cx);
        }
        self.occurrences.name = name.clone();
        let text = self.editor.read(cx).text().clone();
        let Some(name) = name.filter(|_| text.len() <= MOST) else {
            self.occurrences.finding = Task::ready(());
            return;
        };
        self.occurrences.finding = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let finding =
                cx.background_spawn(async move { word_matches(&text.to_string(), &name) });
            let found = finding.await;
            let _ = this.update(cx, |this, cx| {
                // Edited since: the next draw looks again.
                if this.occurrences.stale {
                    return;
                }
                // One place is the cursor's.
                let found = if found.len() > 1 { found } else { Vec::new() };
                let color = fill(cx);
                let fills = (found.into_iter())
                    .map(|range| {
                        RangeDecoration::new(range)
                            .with_style(RangeDecorationStyle::Fill)
                            .with_color(color)
                    })
                    .collect();
                this.decorations.occurrences.set(fills, cx);
                cx.notify();
            });
        });
    }

    /// The bytes filled as places of the name at the cursor.
    pub fn occurrences(&self, cx: &App) -> Vec<Range<usize>> {
        self.decorations.occurrences.get_ranges(cx)
    }
}
