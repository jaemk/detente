//! The conflict view (CONFLI-1, CONFLI-2, CONFLI-4): the unmerged files beside one file's
//! regions in three aligned columns (ours, result, theirs) under a toolbar.

use std::collections::BTreeSet;

use detente_core::git::Repo;
use detente_core::resolution::{Choice, Cursor, Region, Session, State};
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, h_flex, v_flex};
use gpui::{
    App, Context, FocusHandle, Hsla, IntoElement, SharedString, Window, div, prelude::*, px,
};

use crate::{
    AcceptBase, AcceptOurs, AcceptOursThenTheirs, AcceptTheirs, AcceptTheirsThenOurs, MagicWand,
    MarkResolved, NextConflict, PreviousConflict, Reopen,
};

/// Unchanged text longer than this many lines shows only its ends.
pub const COLLAPSE_LINES: usize = 8;
/// Lines kept at each end of collapsed unchanged text.
const CONTEXT_LINES: usize = 3;

/// `text` for display: without its final line break, and when `collapse` and longer than
/// `COLLAPSE_LINES`, its first and last `CONTEXT_LINES` lines around a count of the rest.
pub fn display(text: &str, collapse: bool) -> String {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let lines: Vec<&str> = text.split('\n').collect();
    if !collapse || lines.len() <= COLLAPSE_LINES {
        return text.to_owned();
    }
    let hidden = lines.len() - 2 * CONTEXT_LINES;
    let mut out = lines[..CONTEXT_LINES].join("\n");
    out.push_str(&format!("\n... {hidden} unchanged lines ...\n"));
    out.push_str(&lines[lines.len() - CONTEXT_LINES..].join("\n"));
    out
}

pub struct ConflictView {
    pub session: Session,
    repo: Option<Repo>,
    /// The file shown.
    pub file: usize,
    /// The conflict acted on, in `file` when set.
    pub cursor: Option<Cursor>,
    /// Files written and staged by `MarkResolved`.
    pub staged: BTreeSet<usize>,
    pub status: String,
    focus: FocusHandle,
}

impl ConflictView {
    /// A view over `session`; `repo` is where `MarkResolved` writes and stages.
    pub fn new(
        session: Session,
        repo: Option<Repo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        window.set_window_title("detente: conflicts");
        let cursor = session.next_open(None);
        let mut view = ConflictView {
            file: cursor.map_or(0, |c| c.file),
            session,
            repo,
            cursor,
            staged: BTreeSet::new(),
            status: String::new(),
            focus,
        };
        view.status = view.summary();
        view
    }

    /// Open conflicts left, across files.
    pub fn summary(&self) -> String {
        match self.session.open_count() {
            0 => "no conflicts left".into(),
            1 => "1 conflict left".into(),
            n => format!("{n} conflicts left"),
        }
    }

    fn go(&mut self, to: Option<Cursor>) {
        if let Some(c) = to {
            self.file = c.file;
        }
        self.cursor = to;
    }

    /// Shows `file`, at its first open conflict.
    pub fn select_file(&mut self, file: usize) {
        if file >= self.session.files.len() {
            return;
        }
        self.file = file;
        self.cursor = self.session.files[file]
            .open()
            .next()
            .map(|region| Cursor { file, region });
    }

    /// Makes conflict `region` of the shown file the current one.
    pub fn select_region(&mut self, region: usize) {
        self.cursor = Some(Cursor {
            file: self.file,
            region,
        });
    }

    pub fn next(&mut self) {
        let to = self.session.next_open(self.cursor);
        self.go(to);
    }

    pub fn previous(&mut self) {
        let to = self.session.previous_open(self.cursor);
        self.go(to);
    }

    pub fn magic_wand(&mut self) {
        let settled = self.session.magic_wand();
        self.status = format!("magic wand settled {settled}; {}", self.summary());
        if !self.current_is_open() {
            let to = self.session.next_open(self.cursor);
            self.go(to.or(self.cursor));
        }
    }

    fn current_is_open(&self) -> bool {
        self.cursor.is_some_and(|c| {
            matches!(
                self.session.files[c.file].regions.get(c.region),
                Some(Region::Conflict {
                    state: State::Open,
                    ..
                })
            )
        })
    }

    /// Sets the current conflict's state; settling one moves to the next open conflict.
    pub fn set(&mut self, state: State) {
        let Some(c) = self.cursor else { return };
        let settles = state != State::Open;
        if !self.session.files[c.file].set(c.region, state) {
            return;
        }
        self.staged.remove(&c.file);
        if settles && let Some(next) = self.session.next_open(Some(c)) {
            self.go(Some(next));
        }
        self.status = self.summary();
    }

    /// Writes the shown file and stages it, when it has no open conflicts (CONFLI-5).
    pub fn mark_resolved(&mut self) {
        let Some(f) = self.session.files.get(self.file) else {
            return;
        };
        let path = f.path.display().to_string();
        if !f.is_resolved() {
            self.status = format!("{path} still has open conflicts");
            return;
        }
        let Some(repo) = &self.repo else {
            self.status = format!("{path}: no repository to write to");
            return;
        };
        let written = std::fs::write(repo.root().join(&f.path), f.result())
            .map_err(|e| e.to_string())
            .and_then(|()| repo.add(&f.path).map_err(|e| e.to_string()));
        self.status = match written {
            Ok(()) => {
                self.staged.insert(self.file);
                format!("{path} resolved and staged; {}", self.summary())
            }
            Err(error) => format!("{path}: {error}"),
        };
    }

    fn toolbar(&self) -> impl IntoElement {
        let button = |id: &'static str, label: &'static str, action: Box<dyn gpui::Action>| {
            Button::new(id)
                .ghost()
                .label(label)
                .on_click(move |_, window, cx| {
                    window.dispatch_action(action.boxed_clone(), cx);
                })
        };
        h_flex()
            .gap_1()
            .p_1()
            .child(button("wand", "Magic wand", Box::new(MagicWand)))
            .child(button("previous", "Previous", Box::new(PreviousConflict)))
            .child(button("next", "Next", Box::new(NextConflict)))
            .child(button("ours", "Ours", Box::new(AcceptOurs)))
            .child(button("theirs", "Theirs", Box::new(AcceptTheirs)))
            .child(button(
                "ours-theirs",
                "Ours + theirs",
                Box::new(AcceptOursThenTheirs),
            ))
            .child(button(
                "theirs-ours",
                "Theirs + ours",
                Box::new(AcceptTheirsThenOurs),
            ))
            .child(button("base", "Base", Box::new(AcceptBase)))
            .child(button("reopen", "Reopen", Box::new(Reopen)))
            .child(button("resolved", "Mark resolved", Box::new(MarkResolved)))
    }

    fn file_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (active, muted, border) = (theme.list_active, theme.muted_foreground, theme.border);
        let files = self.session.files.iter().enumerate().map(|(i, f)| {
            let open = f.open().count();
            let state = if self.staged.contains(&i) {
                "staged".to_owned()
            } else if open == 0 {
                "resolved".to_owned()
            } else {
                open.to_string()
            };
            div()
                .id(("file", i))
                .px_2()
                .py_1()
                .when(i == self.file, |d| d.bg(active))
                .child(
                    h_flex()
                        .justify_between()
                        .gap_2()
                        .child(f.path.display().to_string())
                        .child(div().text_color(muted).child(state)),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_file(i);
                    cx.notify();
                }))
        });
        let other = self.session.other.iter().map(|(path, _)| {
            div()
                .px_2()
                .py_1()
                .text_color(muted)
                .child(format!("{} (not text)", path.display()))
        });
        v_flex()
            .id("files")
            .w(px(260.0))
            .h_full()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(border)
            .children(files)
            .children(other)
    }

    fn regions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let mono = theme.mono_font_family.clone();
        let (border, muted, accent) = (theme.border, theme.muted_foreground, theme.accent);
        let (open_bg, auto_bg, chosen_bg, merged_bg) = (
            theme.danger.opacity(0.15),
            theme.success.opacity(0.15),
            theme.info.opacity(0.15),
            theme.warning.opacity(0.10),
        );
        let cell = |text: String, bg: Option<Hsla>| {
            div()
                .flex_1()
                .min_w_0()
                .px_2()
                .overflow_hidden()
                .when_some(bg, |d, bg| d.bg(bg))
                .child(SharedString::from(text))
        };
        let header = h_flex()
            .border_b_1()
            .border_color(border)
            .text_color(muted)
            .child(cell("Ours".into(), None))
            .child(cell("Result".into(), None))
            .child(cell("Theirs".into(), None));
        let rows = self
            .session
            .files
            .get(self.file)
            .into_iter()
            .flat_map(|f| f.regions.iter().enumerate())
            .map(|(i, region)| {
                let current = self.cursor
                    == Some(Cursor {
                        file: self.file,
                        region: i,
                    });
                let (side_bg, result_bg, result) = match region {
                    Region::Unchanged(_) => (None, None, region.result().unwrap_or_default()),
                    Region::Merged { .. } => (
                        Some(merged_bg),
                        Some(merged_bg),
                        region.result().unwrap_or_default(),
                    ),
                    Region::Conflict { state, .. } => {
                        let bg = match state {
                            State::Open => open_bg,
                            State::Auto(_) => auto_bg,
                            State::Chosen(_) => chosen_bg,
                        };
                        let result = region
                            .result()
                            .unwrap_or_else(|| "(unresolved)\n".to_owned());
                        (Some(open_bg), Some(bg), result)
                    }
                };
                let collapse = matches!(region, Region::Unchanged(_));
                let row = h_flex()
                    .id(("region", i))
                    .items_start()
                    .border_1()
                    .border_color(if current {
                        accent
                    } else {
                        gpui::transparent_black()
                    })
                    .child(cell(display(region.ours(), collapse), side_bg))
                    .child(cell(display(&result, collapse), result_bg))
                    .child(cell(display(region.theirs(), collapse), side_bg));
                if matches!(region, Region::Conflict { .. }) {
                    row.on_click(cx.listener(move |this, _, _, cx| {
                        this.select_region(i);
                        cx.notify();
                    }))
                } else {
                    row
                }
            })
            .collect::<Vec<_>>();
        v_flex()
            .id("regions")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .font_family(mono)
            .text_sm()
            .child(header)
            .children(rows)
    }
}

impl Render for ConflictView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (bg, fg, border) = (theme.background, theme.foreground, theme.border);
        let updated = |cx: &mut Context<Self>| cx.notify();
        v_flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .track_focus(&self.focus)
            .on_action(cx.listener(move |this, _: &MagicWand, _, cx| {
                this.magic_wand();
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &NextConflict, _, cx| {
                this.next();
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &PreviousConflict, _, cx| {
                this.previous();
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &AcceptOurs, _, cx| {
                this.set(State::Chosen(Choice::Ours));
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &AcceptTheirs, _, cx| {
                this.set(State::Chosen(Choice::Theirs));
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &AcceptOursThenTheirs, _, cx| {
                this.set(State::Chosen(Choice::OursThenTheirs));
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &AcceptTheirsThenOurs, _, cx| {
                this.set(State::Chosen(Choice::TheirsThenOurs));
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &AcceptBase, _, cx| {
                this.set(State::Chosen(Choice::Base));
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &Reopen, _, cx| {
                this.set(State::Open);
                updated(cx);
            }))
            .on_action(cx.listener(move |this, _: &MarkResolved, _, cx| {
                this.mark_resolved();
                updated(cx);
            }))
            .child(
                div()
                    .border_b_1()
                    .border_color(border)
                    .child(self.toolbar()),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.file_list(cx))
                    .child(self.regions(cx)),
            )
            .child(
                div()
                    .px_2()
                    .py_1()
                    .border_t_1()
                    .border_color(border)
                    .child(self.status.clone()),
            )
    }
}

/// Opens a window resolving `session`.
pub fn open(
    session: Session,
    repo: Option<Repo>,
    cx: &mut App,
) -> anyhow::Result<(gpui::AnyWindowHandle, gpui::Entity<ConflictView>)> {
    crate::open_window("detente: conflicts", cx, move |window, cx| {
        ConflictView::new(session, repo, window, cx)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_collapses_long_unchanged_text() {
        assert_eq!(display("a\nb\n", true), "a\nb");
        assert_eq!(display("a", true), "a");
        let long: String = (1..=10).map(|n| format!("{n}\n")).collect();
        assert_eq!(
            display(&long, true),
            "1\n2\n3\n... 4 unchanged lines ...\n8\n9\n10"
        );
        assert_eq!(display(&long, false), long.trim_end());
    }
}
