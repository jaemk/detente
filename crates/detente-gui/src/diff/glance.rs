//! What a diff shows of an identifier without leaving it: its definition, peeked at (NAVIGA-4), and
//! what its language server says of the one the mouse rests on (NAVIGA-7), with the problems there.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use detente_core::diff::Row;
use detente_core::navigate::{Location, word_at};
use gpui::component::{ActiveTheme, h_flex, v_flex};
use gpui::{
    Anchor, App, AppContext, Bounds, Context, FocusHandle, InteractiveElement, IntoElement,
    MouseMoveEvent, ParentElement, Pixels, Point, StatefulInteractiveElement, Styled, Task, Window,
    anchored, canvas, deferred, div, point, prelude::FluentBuilder, px, size,
};
use lsp_types::DiagnosticSeverity;

use super::drawn::Drawn;
use super::{DiffView, ServerPlace, tab_stops};
use crate::lsp::Ask;
use crate::peek::Peek;
use crate::{Cancel, Confirm, SelectNext, SelectPrevious};

/// How long the mouse rests on an identifier before the server is asked about it.
const REST: Duration = Duration::from_millis(300);

/// How long what is said of an identifier stays once the mouse left it, to be moved onto.
const LEAVE: Duration = Duration::from_millis(150);

/// Asks the window to show `to` in revision `rev` (the work tree when `None`) in a code view, with
/// its text when it is outside the repository: emitted when a peek is entered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenPeeked {
    pub rev: Option<String>,
    pub to: Location,
    pub text: Option<String>,
}

impl gpui::EventEmitter<OpenPeeked> for DiffView {}

/// What is shown over the rows of an identifier.
pub(super) struct Glance {
    peek: Option<Peeking>,
    focus: FocusHandle,
    hover: Option<Hover>,
    /// Where the mouse was when it moved last: the window tells of it again when it draws.
    mouse: Point<Pixels>,
    /// Where the character at the caret was drawn last.
    caret: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// The definitions peeked at, and the revision they are of.
struct Peeking {
    peek: Peek,
    rev: Option<String>,
    /// The first's text, when it is outside the repository.
    read: Option<(std::path::PathBuf, String)>,
}

/// An identifier or a problem the mouse rests on, or the caret is at.
struct Hover {
    /// Where it is drawn.
    at: Bounds<Pixels>,
    problems: Vec<(Option<DiagnosticSeverity>, String)>,
    /// What the server says of it, as Markdown.
    says: Option<String>,
    /// Whether it is shown: the mouse rested, and there is something to say.
    shown: bool,
    /// Whether the mouse is on what is shown.
    over: bool,
    /// Asks the server; another hover takes its place.
    _asking: Task<()>,
}

/// What there is to say of a place in a row.
struct Pointed {
    /// The bytes of the row's text as shown.
    columns: Range<usize>,
    problems: Vec<(Option<DiagnosticSeverity>, String)>,
    place: Option<ServerPlace>,
}

impl Glance {
    pub fn new(cx: &mut App) -> Self {
        Glance {
            peek: None,
            focus: cx.focus_handle(),
            hover: None,
            mouse: Point::default(),
            caret: Rc::default(),
        }
    }
}

/// Where `columns` of a text are drawn: of one that wraps, its first line's.
fn drawn_at(layout: &Drawn, columns: &Range<usize>) -> Option<Bounds<Pixels>> {
    let start = layout.position_for_index(columns.start)?;
    let end = (layout.position_for_index(columns.end)).filter(|end| end.y == start.y);
    let right = end.map_or(layout.bounds().right(), |end| end.x);
    let size = size((right - start.x).max(px(1.)), layout.line_height());
    Some(Bounds::new(start, size))
}

impl DiffView {
    /// The definition peeked at.
    pub fn peek(&self) -> Option<&Peek> {
        self.glance.peek.as_ref().map(|open| &open.peek)
    }

    /// What is said of the identifier the mouse rests on, or the caret is at, while it is shown:
    /// the problems there, and the server's Markdown.
    pub fn hovered(&self) -> Option<(Vec<&str>, Option<&str>)> {
        let hover = self.glance.hover.as_ref().filter(|hover| hover.shown)?;
        let problems = hover.problems.iter().map(|(_, message)| message.as_str());
        Some((problems.collect(), hover.says.as_deref()))
    }

    /// What is at byte `at` of row `row`'s text as shown.
    fn pointed(&self, row: usize, at: usize, cx: &App) -> Option<Pointed> {
        let line = &self.diff.text[self.diff.spans.get(row)?.clone()];
        let at = tab_stops::source(line, at, self.tab_width);
        let on = |range: &Range<usize>| range.contains(&at);
        let word = word_at(line, at).filter(|(range, _)| on(range));
        let problems = self.problems.iter().filter(|p| p.row == row);
        let mut problems: Vec<_> = problems
            .filter(|p| on(&p.columns) || (p.columns.is_empty() && p.columns.start == at))
            .collect();
        problems.sort_by_key(|p| crate::lsp::severity_rank(p.severity));
        let columns = match (&word, problems.first()) {
            (Some((range, _)), _) => range.clone(),
            (None, Some(problem)) => problem.columns.clone(),
            (None, None) => return None,
        };
        Some(Pointed {
            place: (word.as_ref()).and_then(|(range, _)| self.server_place(row, range.start, cx)),
            problems: (problems.iter())
                .map(|p| (p.severity, p.message.clone()))
                .collect(),
            columns: self.shown_offset(line, columns.start)..self.shown_offset(line, columns.end),
        })
    }

    /// The mouse moved to `event` over row `row`, drawn with `layout`, of file `of`: once it rests
    /// on an identifier or a problem, what there is to say of it is shown.
    pub(super) fn point_at(
        &mut self,
        (of, row): (usize, usize),
        layout: &Drawn,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if std::mem::replace(&mut self.glance.mouse, event.position) == event.position {
            return;
        }
        // Secondary is held to follow a name, and a button to select text.
        let busy = event.pressed_button.is_some() || event.modifiers.secondary(cx);
        if busy || self.glance.peek.is_some() {
            self.close_hover(cx);
            return;
        }
        if let Some(hover) = &mut self.glance.hover
            && hover.at.contains(&event.position)
        {
            hover.over = false;
            return;
        }
        let at = layout.index_for_position(event.position).ok();
        let pointed = at.and_then(|at| match of == self.selected {
            true => self.pointed(row, at, cx),
            false => (self.with_kept(of, |this| this.pointed(row, at, cx))).flatten(),
        });
        let drawn = pointed.and_then(|on| Some((drawn_at(layout, &on.columns)?, on)));
        self.close_hover(cx);
        let Some((at, on)) = drawn else {
            return;
        };
        let asked = on.place.and_then(|place| crate::lsp::hover(place, cx));
        if asked.is_some() || !on.problems.is_empty() {
            self.hover(at, on.problems, asked, REST, cx);
        }
    }

    /// Shows what there is to say of the identifier at the caret (`ShowHover`), or says why there
    /// is nothing.
    pub fn show_hover(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.glance.mouse = window.mouse_position();
        let shown = (self.caret()).map(|(line, at)| self.shown_offset(line, at));
        // Right after a name too, as for its definition.
        let pointed = shown.and_then(|at| {
            let before = || self.pointed(self.cursor, at.checked_sub(1)?, cx);
            self.pointed(self.cursor, at, cx).or_else(before)
        });
        let (Some(on), Some(at)) = (pointed, self.glance.caret.get()) else {
            self.status = Some("no identifier at the caret".into());
            return cx.notify();
        };
        let asked = on.place.and_then(|place| crate::lsp::hover(place, cx));
        if asked.is_none() && on.problems.is_empty() {
            self.status = Some(match self.pull.is_some() {
                true => "a hover needs its language server (Actions)".into(),
                false => "a hover needs the file's language server running".into(),
            });
            return cx.notify();
        }
        self.status = None;
        self.hover(at, on.problems, asked, Duration::ZERO, cx);
    }

    /// Shows `problems`, and what the server answers when `asked`, of what is drawn at `at`, once the
    /// mouse rested there for `rest`: none when a key asked, which is told when there is nothing.
    fn hover(
        &mut self,
        at: Bounds<Pixels>,
        problems: Vec<(Option<DiagnosticSeverity>, String)>,
        asked: Option<impl FnOnce(&App) -> Task<Option<String>> + 'static>,
        rest: Duration,
        cx: &mut Context<Self>,
    ) {
        let asking = cx.spawn(async move |this, cx| {
            if !rest.is_zero() {
                cx.background_executor().timer(rest).await;
            }
            let says = match asked {
                Some(ask) => cx.update(|cx| ask(cx)).await,
                None => None,
            };
            let _ = this.update(cx, |this, cx| {
                let Some(hover) = &mut this.glance.hover else {
                    return;
                };
                hover.says = says.filter(|says| !says.trim().is_empty());
                hover.shown = hover.says.is_some() || !hover.problems.is_empty();
                if rest.is_zero() && !hover.shown {
                    this.status = Some("the language server says nothing of it".into());
                }
                cx.notify();
            });
        });
        self.glance.hover = Some(Hover {
            at,
            problems,
            says: None,
            shown: false,
            over: false,
            _asking: asking,
        });
        cx.notify();
    }

    /// Closes what is said of an identifier. True when it was shown.
    pub(super) fn close_hover(&mut self, cx: &mut Context<Self>) -> bool {
        let shown = (self.glance.hover.take()).is_some_and(|hover| hover.shown);
        if shown {
            cx.notify();
        }
        shown
    }

    /// The mouse left the rows, or what is shown over them: it closes unless the mouse is on the
    /// other by then.
    pub(super) fn leave_hover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.glance.hover.is_none() {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(LEAVE).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let mouse = window.mouse_position();
                let on = |hover: &Hover| hover.over || hover.at.contains(&mouse);
                if !this.glance.hover.as_ref().is_some_and(on) {
                    this.close_hover(cx);
                }
            });
        })
        .detach();
    }

    /// What is said of the identifier the mouse rests on, above it, or below it where there is more
    /// room.
    pub(super) fn hover_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let hover = self.glance.hover.as_ref().filter(|hover| hover.shown)?;
        let area = self.lines.viewport_bounds();
        let above = hover.at.top() - area.top();
        let below = area.bottom() - hover.at.bottom();
        let (corner, y, room) = match above > px(200.) || above > below {
            true => (Anchor::BottomLeft, hover.at.top(), above),
            false => (Anchor::TopLeft, hover.at.bottom(), below),
        };
        let theme = cx.theme();
        let problems = hover.problems.iter().map(|(severity, message)| {
            h_flex()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .text_color(crate::lsp::severity_color(*severity, cx))
                        .child(crate::lsp::severity_name(*severity)),
                )
                .child(div().flex_1().min_w_0().child(message.clone()))
        });
        let both = !hover.problems.is_empty() && hover.says.is_some();
        let says = (hover.says.as_ref())
            .map(|says| crate::markdown::hover("diff-hover-says", says, cx).selectable(true));
        let panel = v_flex()
            .id("diff-hover")
            .debug_selector(|| "diff-hover".into())
            .occlude()
            .max_w(px(560.).min(area.size.width))
            .max_h(room.clamp(px(60.), px(320.)))
            .overflow_y_scroll()
            .gap_1()
            .px_2()
            .py_1()
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .rounded_md()
            .shadow_md()
            .text_sm()
            .children(problems)
            .when(both, |d| d.child(div().h(px(1.)).bg(theme.border)))
            .children(says)
            .on_hover(cx.listener(|this, over: &bool, window, cx| {
                if let Some(hover) = &mut this.glance.hover {
                    hover.over = *over;
                }
                if !over {
                    this.leave_hover(window, cx);
                }
            }));
        Some(deferred(
            anchored()
                .anchor(corner)
                .position(point(hover.at.left(), y))
                .snap_to_window()
                .child(panel),
        ))
    }

    /// Notes where the caret is drawn, over the text of row `row` drawn with `layout`: `None` for
    /// the others.
    pub(super) fn caret_note(
        &self,
        row: usize,
        layout: &Drawn,
    ) -> Option<impl IntoElement + use<>> {
        let (line, at) = self.caret().filter(|_| row == self.cursor)?;
        let start = self.shown_offset(line, at);
        let next = line[at..].chars().next().map_or(0, char::len_utf8);
        let columns = start..self.shown_offset(line, at + next);
        let (caret, layout) = (self.glance.caret.clone(), layout.clone());
        let note = canvas(
            move |_, _, _| caret.set(drawn_at(&layout, &columns)),
            |_, _, _, _| {},
        );
        Some(note.absolute().size_full())
    }

    /// Shows the definition of the identifier at the caret by its line, with the focus in it to
    /// step through the others, go to one, or close it (`PeekDefinition`).
    pub fn peek_definition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((name, start)) = self.caret_word().zip(self.caret_start()) else {
            self.status = Some("no identifier at the caret".into());
            return cx.notify();
        };
        self.close_hover(cx);
        let (rev, at) = self.place_of(self.cursor, Some(start), cx);
        let repo = self.repo.clone();
        let found = crate::lsp::look_up(repo, rev.clone(), name.clone(), Ask::Definitions, at, cx);
        self.definitions_asked += 1;
        let id = self.definitions_asked;
        self.searching = Some(name.clone());
        self.status = None;
        cx.notify();
        let (focused, here) = (window.focused(cx), self.path().to_owned());
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.definitions_asked != id {
                    return;
                }
                this.searching = None;
                cx.notify();
                let shown = (rev.as_deref()).map_or("the work tree".into(), crate::short_rev);
                let mut found = match found {
                    Ok(found) => found,
                    Err(error) => return this.status = Some(error),
                };
                found.places.sort_by_key(|to| to.path != here);
                let by = crate::lsp::found_by(found.by_name);
                this.status = Some(match found.places.len() {
                    _ if found.outside => format!("{name} is defined outside the work tree"),
                    0 => format!("no definition of {name} in {shown}"),
                    // It opens, and takes the focus, only where it was asked.
                    _ if window.focused(cx) != focused || this.path() != here => {
                        format!("definition of {name}{by} (not shown: you went on)")
                    }
                    count => {
                        this.glance.peek = Some(Peeking {
                            peek: Peek::new(name.clone(), found.places),
                            rev,
                            read: found.read,
                        });
                        window.focus(&this.glance.focus, cx);
                        this.read_peek(cx);
                        match count {
                            1 => format!("definition of {name} in {shown}{by}"),
                            _ => format!("{count} definitions of {name} in {shown}{by}"),
                        }
                    }
                });
            });
        })
        .detach();
    }

    /// Reads the lines of the definition peeked at, off the UI thread.
    fn read_peek(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.glance.peek else {
            return;
        };
        let Some(to) = open.peek.shown().cloned() else {
            return;
        };
        let (repo, rev, path) = (self.repo.clone(), open.rev.clone(), to.path.clone());
        let read = open.read.clone().filter(|(of, _)| *of == path);
        let read = cx.background_spawn(async move {
            match read {
                Some((_, text)) => Some(text),
                None if path.is_absolute() => std::fs::read_to_string(&path).ok(),
                None => repo.read(rev.as_deref(), &path).ok(),
            }
        });
        cx.spawn(async move |this, cx| {
            let text = read.await;
            let _ = this.update(cx, |this, cx| {
                let open = this.glance.peek.as_mut();
                if let Some(open) = open.filter(|open| open.peek.shown() == Some(&to)) {
                    open.peek.read(text, Self::peek_colors, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn peek_colors(&mut self) -> Option<&mut crate::excerpt::Colors> {
        Some(&mut self.glance.peek.as_mut()?.peek.colors)
    }

    fn step_peek(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.glance.peek {
            open.peek.step(by);
            self.read_peek(cx);
            cx.notify();
        }
    }

    /// Closes the peek, going to the definition shown when `go`, else back to the rows.
    pub fn close_peek(&mut self, go: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.glance.peek.take() else {
            return;
        };
        window.focus(&self.focus, cx);
        if let Some(to) = open.peek.shown().filter(|_| go).cloned() {
            let text = open.read.filter(|(path, _)| *path == to.path);
            cx.emit(OpenPeeked {
                rev: open.rev,
                text: text.map(|(_, text)| text),
                to,
            });
        }
        cx.notify();
    }

    /// The peek, below the caret's line, or above it in the lower half.
    pub(super) fn peek_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let open = self.glance.peek.as_ref()?;
        let area = self.lines.viewport_bounds();
        let caret = self.glance.caret.get();
        let (corner, y, room) = crate::peek::beside(caret, area);
        let width = (area.size.width - px(32.)).min(px(800.)).max(px(240.));
        let left = caret.map_or(area.left(), |caret| caret.left());
        let left = left.min(area.right() - width - px(16.)).max(area.left());
        let close = cx.listener(|this, _, window, cx| this.close_peek(false, window, cx));
        let panel = (open.peek.panel(width, room, close, cx)?)
            .debug_selector(|| "diff-peek".into())
            .track_focus(&self.glance.focus)
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.step_peek(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step_peek(1, cx)))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| {
                this.close_peek(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                this.close_peek(false, window, cx);
            }))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.close_peek(false, window, cx);
            }));
        let at: Point<Pixels> = point(left, y);
        Some(deferred(
            anchored()
                .anchor(corner)
                .position(at)
                .snap_to_window()
                .child(panel),
        ))
    }

    /// The revision row `row` is from (`base` for a removed one, else `rev`), and where byte `at` of
    /// its line is for a language server.
    pub(super) fn place_of(
        &self,
        row: usize,
        at: Option<usize>,
        cx: &App,
    ) -> (Option<String>, Option<ServerPlace>) {
        let rev = match self.diff.rows.get(row) {
            Some(Row::Removed { .. }) => Some(self.base.clone()),
            _ => self.rev.clone(),
        };
        (rev, at.and_then(|at| self.server_place(row, at, cx)))
    }
}
