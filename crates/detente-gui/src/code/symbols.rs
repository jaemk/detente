//! The declarations around the cursor, named in the path bar (NAVIGA-6).

use std::time::Duration;

use detente_core::navigate::{Location, Symbol};
use detente_core::test_here::outcomes::{self, Mark};
use gpui::component::tooltip::Tooltip;
use gpui::component::{ActiveTheme, Icon, IconName, Sizable as _, h_flex};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, CursorStyle, DispatchPhase, EventEmitter, HitboxBehavior,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, PathBuilder,
    Pixels, StatefulInteractiveElement, Styled, div, point, px,
};

use super::{CodeView, GUTTER_WIDTH};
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
    /// The lines that start a test that can be run by itself, in a work tree file.
    tests: Vec<Mark>,
    /// Which reading is the latest.
    epoch: u64,
}

/// Asks the window to run the test that starts at a line (0-based).
pub struct RunTestAt(pub usize);

impl EventEmitter<RunTestAt> for CodeView {}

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
            tests: Vec::new(),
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
        let root = self.marks_changes().then(|| self.repo.root().to_owned());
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
            let read = cx.background_spawn(async move {
                let text = text.to_string();
                let list = detente_core::declarations::outline(&path, &text);
                let tests = root.map(|root| outcomes::marks(&root, &path, &text, &list));
                (list, tests.unwrap_or_default())
            });
            let (list, tests) = read.await;
            let _ = this.update(cx, |this, cx| {
                let now = &mut this.symbols;
                if now.epoch == epoch && (now.list != list || now.tests != tests) {
                    (now.list, now.tests) = (list, tests);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The lines (0-based) marked as a test's, which run it when clicked.
    pub fn tests_marked(&self) -> Vec<usize> {
        self.symbols.tests.iter().map(|mark| mark.line).collect()
    }

    /// Whether the test marked at `line` passed when it was last run, when that is known.
    pub fn test_passed(&self, line: usize, cx: &gpui::App) -> Option<bool> {
        let mark = self.symbols.tests.iter().find(|mark| mark.line == line)?;
        crate::test_run::passed(self.repo.root(), &mark.test, cx)
    }

    /// Where the mark of the test at `line` is drawn, when it is in view.
    pub fn test_bounds(&self, line: usize, cx: &gpui::App) -> Option<gpui::Bounds<Pixels>> {
        let editor = self.editor.read(cx);
        let (height, rows) = (editor.line_height()?, editor.visible_row_range()?);
        let view = editor.input_bounds();
        let text = editor.text();
        if !rows.contains(&line) || line >= text.len_lines(ropey::LineType::LF) {
            return None;
        }
        let at = text.line_to_byte_idx(line, ropey::LineType::LF);
        let top = editor.range_to_bounds(&(at..at))?.top();
        let size = gpui::size(px(GUTTER_WIDTH), height);
        let inside = top >= view.top() && top + height <= view.bottom();
        inside.then(|| gpui::Bounds::new(point(view.left(), top), size))
    }

    /// Paints a mark left of the line numbers where a test starts, a tick once it passed or a
    /// cross once it failed; clicking one runs it.
    pub(super) fn paint_tests(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        let theme = cx.theme();
        let (quiet, good, bad) = (
            theme.muted_foreground.opacity(0.7),
            theme.success,
            theme.danger,
        );
        let tests = self.symbols.tests.clone();
        let of = view.clone();
        gpui::canvas(
            move |_, window, cx| {
                let of = of.read(cx);
                let drawn = tests.into_iter().filter_map(|mark| {
                    let bounds = of.test_bounds(mark.line, cx)?;
                    let hit = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                    let passed = crate::test_run::passed(of.repo.root(), &mark.test, cx);
                    Some((mark.line, bounds, hit, passed))
                });
                drawn.collect::<Vec<_>>()
            },
            move |_, drawn, window, _| {
                for (line, bounds, hit, passed) in drawn {
                    let (center, over) = (bounds.center(), hit.is_hovered(window));
                    let at = |x: f32, y: f32| point(center.x + px(x), center.y + px(y));
                    let (lines, color): (&[&[(f32, f32)]], _) = match passed.filter(|_| !over) {
                        None => (&[&[(-3., -4.), (4., 0.), (-3., 4.)]], quiet),
                        Some(true) => (&[&[(-4., 0.), (-1., 3.), (4., -3.)]], good),
                        Some(false) => (&[&[(-3., -3.), (3., 3.)], &[(-3., 3.), (3., -3.)]], bad),
                    };
                    let color = if over { good } else { color };
                    for line in lines {
                        let mut path = match passed.filter(|_| !over) {
                            None => PathBuilder::fill(),
                            Some(_) => PathBuilder::stroke(px(1.5)),
                        };
                        let points: Vec<_> = line.iter().map(|&(x, y)| at(x, y)).collect();
                        path.add_polygon(&points, passed.is_none() || over);
                        if let Ok(path) = path.build() {
                            window.paint_path(path, color);
                        }
                    }
                    window.set_cursor_style(CursorStyle::PointingHand, &hit);
                    let view = view.clone();
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble
                            && event.button == MouseButton::Left
                            && hit.is_hovered(window)
                        {
                            cx.stop_propagation();
                            view.update(cx, |_, cx| cx.emit(RunTestAt(line)));
                        }
                    });
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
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
