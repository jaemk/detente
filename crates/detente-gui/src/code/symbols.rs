//! The declarations around the cursor, named in the path bar (NAVIGA-6).

use std::time::Duration;

use detente_core::navigate::{Location, Symbol};
use gpui::component::tooltip::Tooltip;
use gpui::component::{ActiveTheme, Icon, IconName, Sizable as _, h_flex};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, InteractiveElement, IntoElement, ParentElement, Pixels,
    StatefulInteractiveElement, Styled, div, px,
};

use super::CodeView;
use crate::chrome::{that_fit, width_of};

/// Between a chevron and its name, and half of what is between the path's parts.
const GAP: Pixels = px(4.);
/// How wide the dot of unsaved edits is.
const DOT: Pixels = px(7.);
/// In place of the outer declarations there is no room for.
const MORE: &str = "\u{2026}";

/// How long after the last edit the declarations are read again.
const SETTLE: Duration = Duration::from_millis(300);

/// The shown file's declarations.
#[derive(Default)]
pub(super) struct Symbols {
    list: Vec<Symbol>,
    /// Which reading is the latest.
    epoch: u64,
}

/// The declarations `line` is in, outermost first.
fn around(symbols: &[Symbol], line: usize) -> Vec<&Symbol> {
    let holds = |symbol: &&Symbol| (symbol.line..=symbol.end).contains(&line);
    symbols.iter().filter(holds).collect()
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

    /// Reads the declarations of the text off the UI thread, `after` the last call for it.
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
                    detente_core::declarations::outline(&path, &text)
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

    /// The path of the shown file, the declarations around the cursor, each leading to its line,
    /// and a dot when it has unsaved edits, in the room there is. The directories go first, then
    /// the outer declarations, so the file's name and the innermost declaration stay.
    pub(super) fn path_line(&self, modified: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let (root, path) = (self.repo.root().to_path_buf(), self.location.path.clone());
        // Not in the tree, so named in full with nothing to click.
        let outside = self.outside().map(|path| match super::log_of(path) {
            Some(check) => format!("Log of check {check}"),
            None => path.display().to_string(),
        });
        let chain: Vec<Symbol> = (self.declarations_around(cx).into_iter())
            .cloned()
            .collect();
        let view = cx.entity().downgrade();
        gpui::container_query(move |size, window, cx| {
            let name = match &outside {
                Some(name) => name.clone(),
                None => (path.file_name())
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            };
            let least = width_of(div().child(name), window, cx).min(size.width * 0.6);
            let file = match outside {
                Some(name) => div()
                    .debug_selector(|| "outside-path".into())
                    .truncate()
                    .child(name)
                    .into_any_element(),
                None => crate::chrome::breadcrumb(&root, &path, cx).into_any_element(),
            };
            let part = |symbol: &Symbol| {
                h_flex()
                    .gap(GAP)
                    .child(chevron(muted))
                    .child(symbol.name.clone())
            };
            // From the innermost out.
            let widths = chain.iter().rev().map(|s| width_of(part(s), window, cx));
            let widths: Vec<Pixels> = widths.collect();
            let more = width_of(
                h_flex().gap(GAP).child(chevron(muted)).child(MORE),
                window,
                cx,
            );
            let beside = GAP * 2. + if modified { DOT + GAP * 2. } else { px(0.) };
            let room = (size.width - least - beside).max(px(0.));
            let fit = that_fit(&widths, more, GAP, room);
            // The innermost is cut short rather than left out, but not to next to nothing.
            let shown = match fit {
                0 if room > px(60.) => chain.len().min(1),
                fit => fit,
            };
            let left_out = shown < chain.len() && shown > 0 && fit > 0;
            let wanted = widths.iter().take(shown);
            let wanted = wanted.fold(px(0.), |all, width| all + *width + GAP);
            let taken = (wanted + if left_out { more } else { px(0.) }).min(room);
            let first = chain.len() - shown;
            let symbols = chain.into_iter().enumerate().skip(first);
            let symbols = symbols.map(|(at, symbol)| {
                let to = Location {
                    path: path.clone(),
                    line: symbol.line,
                    column: symbol.column,
                };
                let view = view.clone();
                h_flex().min_w_0().gap(GAP).child(chevron(muted)).child(
                    div()
                        .id(("symbol", at))
                        .debug_selector(move || format!("symbol-{at}"))
                        .min_w_0()
                        .truncate()
                        .cursor_pointer()
                        .hover(|d| d.underline())
                        .child(symbol.name)
                        .on_click(move |_, window, cx| {
                            let to = to.clone();
                            let _ = view.update(cx, |this, cx| this.navigate(to, window, cx));
                        }),
                )
            });
            h_flex()
                .size_full()
                .gap(GAP * 2.)
                .child(div().min_w_0().child(file))
                .when(shown > 0, |d| {
                    let more = left_out.then(|| {
                        h_flex()
                            .debug_selector(|| "symbols-left-out".into())
                            .flex_none()
                            .gap(GAP)
                            .child(chevron(muted))
                            .child(MORE)
                    });
                    let symbols = h_flex()
                        .id("symbol-path")
                        .flex_none()
                        // Widths are rounded to the display's pixels.
                        .w(taken + px(1.))
                        .gap(GAP)
                        .text_color(muted)
                        .children(more)
                        .children(symbols);
                    d.child(symbols)
                })
                .when(modified, |d| {
                    d.child(
                        div()
                            .id("modified")
                            .flex_none()
                            .size(DOT)
                            .rounded_full()
                            .bg(muted)
                            .tooltip(|window, cx| Tooltip::new("Unsaved edits").build(window, cx)),
                    )
                })
        })
        .flex_1()
        .min_w_0()
        .h_full()
    }
}

/// What comes before each declaration.
fn chevron(color: gpui::Hsla) -> impl IntoElement {
    div().flex_none().child(
        Icon::from(IconName::ChevronRight)
            .xsmall()
            .text_color(color.opacity(0.6)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declarations_around_a_line_hold_it() {
        let outline = detente_core::declarations::outline(
            std::path::Path::new("a.rs"),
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
        // Past the functions, in what holds them.
        assert_eq!(names(7), ["a", "B"]);
        assert_eq!(names(8), ["a"]);
        assert_eq!(names(9), ["f"]);
    }
}
