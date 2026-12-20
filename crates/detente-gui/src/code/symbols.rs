//! The declarations around the cursor, named in the path bar (NAVIGA-6).

use std::time::Duration;

use detente_core::navigate::{Location, Symbol};
use gpui::component::{ActiveTheme, Icon, IconName, Sizable as _, h_flex};
use gpui::{
    AppContext as _, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div,
};

use super::CodeView;

/// How long after the last edit the declarations are read again.
const SETTLE: Duration = Duration::from_millis(300);

/// The shown file's declarations.
#[derive(Default)]
pub(super) struct Symbols {
    list: Vec<Symbol>,
    /// Which reading is the latest.
    epoch: u64,
}

/// The declarations `line` is in or under, outermost first: the last one starting at or before
/// it, and those that one is inside.
fn around(symbols: &[Symbol], line: usize) -> Vec<&Symbol> {
    let before = symbols.iter().rev().skip_while(|s| s.line > line);
    let mut chain: Vec<&Symbol> = Vec::new();
    for symbol in before {
        if chain.last().is_none_or(|inner| symbol.depth < inner.depth) {
            chain.push(symbol);
        }
        if symbol.depth == 0 {
            break;
        }
    }
    chain.reverse();
    chain
}

impl CodeView {
    /// The declarations around the cursor, outermost first.
    pub fn declarations_around(&self, cx: &gpui::App) -> Vec<&Symbol> {
        let line = self.editor.read(cx).cursor_position().line as usize;
        around(&self.symbols.list, line)
    }

    /// Drops the declarations of the file that was shown.
    pub(super) fn forget_symbols(&mut self) {
        self.symbols = Symbols {
            list: Vec::new(),
            epoch: self.symbols.epoch + 1,
        };
    }

    /// Reads the declarations of the text once its edits settle.
    pub(super) fn symbols_edited(&mut self, cx: &mut Context<Self>) {
        self.read_symbols(SETTLE, cx);
    }

    /// Reads the declarations of the text off the UI thread, `after` the last call for it. Prose
    /// has none: a line of it starting with a word such as "type" declares nothing.
    pub(super) fn read_symbols(&mut self, after: Duration, cx: &mut Context<Self>) {
        self.symbols.epoch += 1;
        let epoch = self.symbols.epoch;
        let path = self.shown.borrow().clone();
        if self.scratch {
            return;
        }
        cx.spawn(async move |this, cx| {
            if !after.is_zero() {
                cx.background_executor().timer(after).await;
            }
            let text = this.update(cx, |this, cx| {
                (this.symbols.epoch == epoch).then(|| this.editor.read(cx).text().clone())
            });
            let Ok(Some(text)) = text else {
                return;
            };
            let list = cx
                .background_spawn(async move {
                    let text = text.to_string();
                    match crate::language_for(&path, &text) {
                        None | Some("markdown") => Vec::new(),
                        Some(_) => detente_core::navigate::outline(&text),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.symbols.epoch == epoch && this.symbols.list != list {
                    this.symbols.list = list;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The declarations around the cursor, each leading to its line. Cut from the left when
    /// there is no room, so the innermost stays.
    pub(super) fn symbol_path(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let chain: Vec<Symbol> = (self.declarations_around(cx).into_iter())
            .cloned()
            .collect();
        h_flex()
            .id("symbol-path")
            .min_w_0()
            .justify_end()
            .overflow_hidden()
            .gap_1()
            .text_color(muted)
            .children(chain.into_iter().enumerate().map(|(at, symbol)| {
                let path = self.location.path.clone();
                let (line, column) = (symbol.line, symbol.column);
                h_flex()
                    .flex_none()
                    .gap_1()
                    .child(
                        Icon::from(IconName::ChevronRight)
                            .xsmall()
                            .text_color(muted.opacity(0.6)),
                    )
                    .child(
                        div()
                            .id(("symbol", at))
                            .debug_selector(move || format!("symbol-{at}"))
                            .cursor_pointer()
                            .hover(|d| d.underline())
                            .child(symbol.name)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let to = Location {
                                    path: path.clone(),
                                    line,
                                    column,
                                };
                                this.navigate(to, window, cx);
                            })),
                    )
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declarations_around_a_line_are_the_last_before_it_and_its_holders() {
        let outline = detente_core::navigate::outline(
            "use x;\nmod a {\n    impl B {\n        fn c() {}\n        fn d() {\n            e();\n        }\n    }\n}\nfn f() {}\n",
        );
        let names = |line| {
            (around(&outline, line).iter())
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
        };
        assert!(names(0).is_empty());
        assert_eq!(names(1), ["a"]);
        assert_eq!(names(5), ["a", "B", "d"]);
        assert_eq!(names(9), ["f"]);
    }
}
