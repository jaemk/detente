//! Going from an identifier in the conflict view to its definition or references, in its
//! column's revision, and peeking at the definition (CONFLI-6).

use std::ops::Range;

use detente_core::git::Repo;
use detente_core::navigate::Location;
use detente_core::resolution::Region;
use gpui::component::Theme;
use gpui::{
    Action, AppContext as _, Context, FocusHandle, HighlightStyle, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Point, Task, Window, anchored, deferred, point, px,
};

use super::cell::Spot;
use super::{ConflictView, Show, Side, base_rev, display, display_numbers};
use crate::chrome::fill_over;
use crate::find_bar::found_fill;
use crate::lsp::Ask;
use crate::peek::Peek;
use crate::{Cancel, Confirm, SelectNext, SelectPrevious};

/// Places found from a conflict, for the workspace to show in a code view tab: the first, with
/// the picker when there are several or they are `listed`.
pub struct ShowDefinitions {
    pub repo: Repo,
    pub rev: Option<String>,
    pub found: Vec<Location>,
    /// What they are: `references to x in HEAD`.
    pub what: String,
    /// Whether one alone is listed too rather than gone to, as references are.
    pub listed: bool,
}

impl gpui::EventEmitter<ShowDefinitions> for ConflictView {}

/// An identifier in a cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub side: Side,
    pub region: usize,
    /// The line of the region's text, from 0.
    pub line: usize,
    /// The bytes of the line.
    pub columns: Range<usize>,
    pub name: String,
}

/// What a peek shows, and the revision it is of.
pub struct Peeking {
    pub peek: Peek,
    repo: Repo,
    rev: Option<String>,
}

/// What a [`ConflictView`] keeps for navigating.
pub struct Navigation {
    /// The identifier last clicked, which the keys and the menu are for.
    pub word: Option<Word>,
    /// Where its line was drawn last.
    spot: Spot,
    /// The definition being peeked at, while one is.
    pub peek: Option<Peeking>,
    focus: FocusHandle,
    /// Counts the searches: only the latest one's answer is taken.
    searches: usize,
}

impl Navigation {
    pub(super) fn new(cx: &mut Context<ConflictView>) -> Self {
        Navigation {
            word: None,
            spot: Spot::default(),
            peek: None,
            focus: cx.focus_handle(),
            searches: 0,
        }
    }

    /// Forgets the places in a file no longer shown.
    pub(super) fn left_file(&mut self) {
        self.word = None;
        self.peek = None;
    }
}

/// The revision `side`'s code is of, `None` for the work tree. Blocks.
fn revision(repo: &Repo, side: Side) -> Result<Option<String>, String> {
    let rev = match side {
        Side::Ours => Some("HEAD".to_owned()),
        Side::Result => return Ok(None),
        Side::Theirs => repo.their_head().map(str::to_owned),
        Side::Base => base_rev(repo),
    };
    let none = "no merge, rebase, cherry-pick, revert, or am in progress";
    rev.map(Some).ok_or_else(|| none.into())
}

/// What a search found, and the repository and revision searched.
struct Found {
    repo: Repo,
    rev: Option<String>,
    places: Vec<Location>,
}

impl Found {
    fn shown(&self) -> &str {
        self.rev.as_deref().unwrap_or("the work tree")
    }
}

impl ConflictView {
    /// The identifier the navigation keys are for.
    pub fn word(&self) -> Option<&Word> {
        self.nav.word.as_ref()
    }

    /// The peek open over the rows.
    pub fn peek(&self) -> Option<&Peek> {
        self.nav.peek.as_ref().map(|p| &p.peek)
    }

    /// Makes `word` the identifier the navigation keys are for, or none.
    pub fn choose_word(&mut self, word: Option<Word>, cx: &mut Context<Self>) {
        self.nav.spot.set(None);
        self.nav.word = word;
        cx.notify();
    }

    /// Searches `side`'s revision for `name`, the shown file's places first, off the UI thread.
    /// `None` when there is no repository, which the status says; else the search and its number.
    fn search(
        &mut self,
        side: Side,
        name: &str,
        ask: Ask,
        cx: &mut Context<Self>,
    ) -> Option<(usize, Task<Result<Found, String>>)> {
        cx.notify();
        let Some(repo) = self.repo.clone() else {
            self.status = format!("{name}: no repository to search");
            return None;
        };
        let here = self.path();
        let query = name.to_owned();
        self.nav.searches += 1;
        self.status = format!("searching for {} {name}...", ask.of());
        let search = cx.background_spawn(async move {
            let rev = revision(&repo, side)?;
            let found = match ask {
                Ask::References => repo.references(rev.as_deref(), &query),
                _ => repo.definitions(rev.as_deref(), &query),
            };
            let mut places = found.map_err(|e| e.to_string())?;
            places.sort_by_key(|l| l.path != here);
            Ok(Found { repo, rev, places })
        });
        Some((self.nav.searches, search))
    }

    /// Looks up `name` in `side`'s revision and opens the first definition, preferring the shown
    /// file, in a code view tab.
    pub fn open_definition(&mut self, side: Side, name: String, cx: &mut Context<Self>) {
        self.look_up(side, name, Ask::Definitions, cx);
    }

    /// Shows the file of non-text conflict `i` (of the session's `other`) in a code view tab, as
    /// the work tree has it: git leaves the one version there, or of two, ours. The status says why
    /// it is a conflict when nothing is there to show.
    pub fn open_other(&mut self, i: usize, cx: &mut Context<Self>) {
        let (Some(repo), Some((path, error))) = (&self.repo, self.session.other.get(i)) else {
            return;
        };
        if !repo.root().join(path).is_file() {
            self.status = format!("{}: {}", path.display(), error.message);
            return cx.notify();
        }
        cx.emit(ShowDefinitions {
            repo: repo.clone(),
            rev: None,
            found: vec![Location {
                path: path.clone(),
                line: 0,
                column: 0,
            }],
            what: String::new(),
            listed: false,
        });
    }

    /// Goes to the definition of the identifier last clicked.
    pub fn go_to_definition(&mut self, cx: &mut Context<Self>) {
        self.look_up_word(Ask::Definitions, cx);
    }

    /// Lists the references to the identifier last clicked in a code view tab.
    pub fn find_references(&mut self, cx: &mut Context<Self>) {
        self.look_up_word(Ask::References, cx);
    }

    fn look_up_word(&mut self, ask: Ask, cx: &mut Context<Self>) {
        match self.nav.word.clone() {
            Some(word) => self.look_up(word.side, word.name, ask, cx),
            None => self.no_word(cx),
        }
    }

    fn no_word(&mut self, cx: &mut Context<Self>) {
        self.status = "click an identifier first".into();
        cx.notify();
    }

    fn look_up(&mut self, side: Side, name: String, ask: Ask, cx: &mut Context<Self>) {
        let Some((id, search)) = self.search(side, &name, ask, cx) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let found = search.await;
            let _ = this.update(cx, |this, cx| {
                if this.nav.searches != id {
                    return;
                }
                cx.notify();
                let found = match found {
                    Ok(found) => found,
                    Err(error) => {
                        this.status = error;
                        return;
                    }
                };
                let shown = found.shown();
                let count = found.places.len();
                let listed = ask != Ask::Definitions;
                let what = format!("{} {name} in {shown}", ask.of());
                this.status = match found.places.as_slice() {
                    [] if listed => format!("no {what}"),
                    [] => format!("no definition of {name} in {shown}"),
                    [to] if !listed => {
                        format!("{name}: {}:{} in {shown}", to.path.display(), to.line + 1)
                    }
                    _ if listed => format!("{count} {what}"),
                    _ => format!("{name}: {count} definitions in {shown}"),
                };
                if count > 0 {
                    cx.emit(ShowDefinitions {
                        repo: found.repo,
                        rev: found.rev,
                        found: found.places,
                        what,
                        listed,
                    });
                }
            });
        })
        .detach();
    }

    /// Shows the definition of the identifier last clicked by its line, with the focus in it to
    /// step through the others, go to one, or close it.
    pub fn peek_definition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(word) = self.nav.word.clone() else {
            return self.no_word(cx);
        };
        let search = self.search(word.side, &word.name, Ask::Definitions, cx);
        let Some((id, search)) = search else {
            return;
        };
        let focused = window.focused(cx);
        cx.spawn_in(window, async move |this, cx| {
            let found = search.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.nav.searches != id {
                    return;
                }
                cx.notify();
                let name = word.name;
                match found {
                    Err(error) => this.status = error,
                    Ok(found) if found.places.is_empty() => {
                        this.status = format!("no definition of {name} in {}", found.shown());
                    }
                    // The peek takes the focus only from where it was asked.
                    Ok(_) if window.focused(cx) != focused => {
                        this.status = format!("definition of {name} (not shown: the focus moved)");
                    }
                    Ok(found) => {
                        let count = found.places.len();
                        this.status = match count {
                            1 => format!("definition of {name} in {}", found.shown()),
                            _ => format!("{count} definitions of {name} in {}", found.shown()),
                        };
                        this.nav.peek = Some(Peeking {
                            peek: Peek::new(name, found.places),
                            repo: found.repo,
                            rev: found.rev,
                        });
                        window.focus(&this.nav.focus, cx);
                        this.read_peek(cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Reads the lines of the peeked definition shown, off the UI thread.
    fn read_peek(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.nav.peek else {
            return;
        };
        let Some(to) = open.peek.shown().cloned() else {
            return;
        };
        let (repo, rev, path) = (open.repo.clone(), open.rev.clone(), to.path.clone());
        let read = cx.background_spawn(async move { repo.read(rev.as_deref(), &path).ok() });
        cx.spawn(async move |this, cx| {
            let text = read.await;
            let _ = this.update(cx, |this, cx| {
                let open = this.nav.peek.as_mut();
                if let Some(open) = open.filter(|open| open.peek.shown() == Some(&to)) {
                    open.peek.read(text, Self::peek_colors, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn peek_colors(&mut self) -> Option<&mut crate::excerpt::Colors> {
        Some(&mut self.nav.peek.as_mut()?.peek.colors)
    }

    fn peek_step(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.nav.peek {
            open.peek.step(by);
            self.read_peek(cx);
            cx.notify();
        }
    }

    /// Closes the peek, going to the definition shown when `go`, else back to the rows.
    pub fn close_peek(&mut self, go: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.nav.peek.take() else {
            return;
        };
        window.focus(&self.focus, cx);
        if let Some(to) = open.peek.shown().filter(|_| go) {
            cx.emit(ShowDefinitions {
                repo: open.repo,
                rev: open.rev,
                found: vec![to.clone()],
                what: "definitions".into(),
                listed: false,
            });
        }
        cx.notify();
    }

    /// The peek, below the line of the identifier, or above it in the lower half.
    pub(super) fn peek_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let open = self.nav.peek.as_ref()?;
        let rows = self.rows.viewport_bounds();
        let line = (self.nav.spot.get())
            .filter(|line| line.top() >= rows.top() && line.bottom() <= rows.bottom());
        let width = (rows.size.width - px(32.)).min(px(720.)).max(px(240.));
        let (anchor, top, room) = crate::peek::beside(line, rows);
        let left = line.map_or(rows.left(), |line| line.left());
        let left = left.min(rows.right() - width - px(16.)).max(rows.left());
        let close = cx.listener(|this, _, window, cx| this.close_peek(false, window, cx));
        let panel = (open.peek.panel(width, room, close, cx)?)
            .debug_selector(|| "conflict-peek".into())
            .track_focus(&self.nav.focus)
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.peek_step(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.peek_step(1, cx)))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| {
                this.close_peek(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                this.close_peek(false, window, cx);
            }))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.close_peek(false, window, cx);
            }));
        Some(deferred(
            anchored()
                .anchor(anchor)
                .position(point(left, top))
                .snap_to_window()
                .child(panel),
        ))
    }

    /// Opens the right-click menu of region `region`, on identifier `word` when there is one.
    pub(super) fn open_menu(
        &mut self,
        region: usize,
        word: Option<Word>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        let file = self.session.files.get(self.file);
        let region_at = file.and_then(|f| f.regions.get(region));
        if matches!(region_at, Some(Region::Conflict { .. })) {
            self.select_region(region);
        }
        self.choose_word(word, cx);
        crate::chrome::menu_of(self.menu_items(region), window, cx).show(at, window, cx);
    }

    /// The items of region `region`'s right-click menu, in groups: those for the identifier when
    /// one was clicked, and those for the conflict when it is one.
    pub fn menu_items(&self, region: usize) -> Vec<Vec<(&'static str, Box<dyn Action>)>> {
        let mut groups: Vec<Vec<(&'static str, Box<dyn Action>)>> = Vec::new();
        if self.nav.word.is_some() {
            groups.push(vec![
                ("Go to Definition", Box::new(crate::GoToDefinition)),
                ("Peek Definition", Box::new(crate::PeekDefinition)),
                ("Find References", Box::new(crate::FindReferences)),
            ]);
        }
        let file = self.session.files.get(self.file);
        let region = file.and_then(|f| f.regions.get(region));
        if matches!(region, Some(Region::Conflict { .. })) {
            groups.push(vec![
                ("Take Ours", Box::new(crate::AcceptOurs)),
                ("Take Theirs", Box::new(crate::AcceptTheirs)),
                ("Edit Result", Box::new(crate::EditResult)),
            ]);
        }
        groups.push(vec![
            ("Edit Whole Result", Box::new(crate::EditWholeResult)),
            ("Find...", Box::new(crate::FindInConflicts)),
        ]);
        groups
    }

    /// `styles`, those of `display(text, show)`, with the find bar's matches and the identifier
    /// last clicked filled, in region `region`'s cell in `side`.
    pub(super) fn mark_words(
        &self,
        region: usize,
        side: Side,
        text: &str,
        show: Show,
        styles: Vec<(Range<usize>, HighlightStyle)>,
        theme: &Theme,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let word = (self.nav.word.as_ref()).filter(|w| (w.region, w.side) == (region, side));
        if word.is_none() && !self.find.open {
            return styles;
        }
        let (mut found, mut chosen) = (Vec::new(), Vec::new());
        let mut start = 0;
        let shown = display(text, show);
        for (part, number) in shown.split('\n').zip(display_numbers(text, show, 0)) {
            let at = start;
            start += part.len() + 1;
            // The count of the lines hidden is not the file's.
            let Some(line) = number.map(|number| number - 1) else {
                continue;
            };
            let shift = |r: &Range<usize>| at + r.start..at + r.end;
            for (columns, current) in self.find.on_line(region, side, line, part) {
                found.push((shift(&columns), found_fill(current, theme)));
            }
            if let Some(word) = word
                .filter(|w| w.line == line && part.get(w.columns.clone()) == Some(w.name.as_str()))
            {
                chosen.push((shift(&word.columns), theme.selection));
            }
        }
        fill_over(fill_over(styles, found), chosen)
    }

    /// The lines of region `region` in `side` whose places on screen are kept.
    pub(super) fn spots(&self, region: usize, side: Side) -> Vec<(usize, Spot)> {
        let word = (self.nav.word.as_ref())
            .filter(|w| (w.region, w.side) == (region, side))
            .map(|w| (w.line, self.nav.spot.clone()));
        word.into_iter()
            .chain(self.find.spot(region, side))
            .collect()
    }
}
