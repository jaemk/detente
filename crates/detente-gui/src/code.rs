//! The code view (NAVIGA-1, NAVIGA-3, NAVIGA-8): one file of a revision in a read-only editor,
//! with go to definition by secondary-click or F12 and back/forward history.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::str::FromStr;

use detente_core::git::Repo;
use detente_core::navigate::{Location, word_at};
use gpui::component::input::{DefinitionProvider, Editor, EditorState, Position, Rope};
use gpui::component::{ActiveTheme, h_flex, v_flex};
use gpui::{App, Context, Entity, Task, WeakEntity, Window, div, prelude::*};
use lsp_types::{LocationLink, Range, ShowDocumentParams, Uri};

use crate::{GoBack, GoForward};

/// The URI scheme of locations within the view's revision.
const SCHEME: &str = "detente";

fn uri(path: &Path) -> Option<Uri> {
    Uri::from_str(&format!("{SCHEME}:///{}", path.display())).ok()
}

fn path_of(uri: &Uri) -> Option<PathBuf> {
    let text = uri.as_str().strip_prefix(SCHEME)?.strip_prefix(":///")?;
    Some(PathBuf::from(text))
}

/// Answers definition requests from the repository's definition index.
struct Definitions {
    repo: Repo,
    rev: Option<String>,
    /// The file shown, ranked first among candidates.
    path: Rc<std::cell::RefCell<PathBuf>>,
}

impl DefinitionProvider for Definitions {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Vec<LocationLink>>> {
        let text = text.to_string();
        let Some((_, name)) = word_at(&text, offset) else {
            return Task::ready(Ok(Vec::new()));
        };
        let name = name.to_owned();
        let (repo, rev, here) = (
            self.repo.clone(),
            self.rev.clone(),
            self.path.borrow().clone(),
        );
        cx.background_spawn(async move {
            let found = repo.definitions(rev.as_deref(), &name)?;
            Ok(links(found, &here))
        })
    }
}

/// `found` as links, those in `here` first.
fn links(mut found: Vec<Location>, here: &Path) -> Vec<LocationLink> {
    found.sort_by_key(|l| l.path != here);
    found
        .into_iter()
        .filter_map(|l| {
            let at = Position::new(l.line as u32, l.column as u32);
            let range = Range::new(at, at);
            Some(LocationLink {
                origin_selection_range: None,
                target_uri: uri(&l.path)?,
                target_range: range,
                target_selection_range: range,
            })
        })
        .collect()
}

pub struct CodeView {
    repo: Repo,
    /// The revision shown, or the work tree when `None`.
    pub rev: Option<String>,
    /// Where the view is.
    pub location: Location,
    pub editor: Entity<EditorState>,
    shown: Rc<std::cell::RefCell<PathBuf>>,
    /// Locations to go back to, most recent last.
    pub back: Vec<Location>,
    /// Locations to go forward to, most recent last.
    pub forward: Vec<Location>,
    pub status: String,
}

impl CodeView {
    /// A view of `location` in revision `rev` of `repo`.
    pub fn new(
        repo: Repo,
        rev: Option<String>,
        location: Location,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let shown = Rc::new(std::cell::RefCell::new(PathBuf::new()));
        let provider = Rc::new(Definitions {
            repo: repo.clone(),
            rev: rev.clone(),
            path: shown.clone(),
        });
        let view = cx.entity().downgrade();
        let editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx);
            state.lsp_mut().definition_provider = Some(provider);
            state.lsp_mut().show_document = Some(Rc::new(
                move |params: &ShowDocumentParams, window: &mut Window, cx: &mut App| {
                    follow(view.clone(), params, window, cx)
                },
            ));
            state
        });
        let mut code = CodeView {
            repo,
            rev,
            location: location.clone(),
            editor,
            shown,
            back: Vec::new(),
            forward: Vec::new(),
            status: String::new(),
        };
        code.show(location, window, cx);
        code
    }

    /// The window title for the view.
    pub fn title(&self) -> String {
        let rev = self.rev.as_deref().unwrap_or("work tree");
        format!("detente: {} @ {rev}", self.location.path.display())
    }

    /// Shows `to` without touching the history.
    fn show(&mut self, to: Location, window: &mut Window, cx: &mut Context<Self>) {
        let same_file = *self.shown.borrow() == to.path;
        if !same_file {
            match self.repo.read(self.rev.as_deref(), &to.path) {
                Ok(text) => {
                    let language = crate::language_for(&to.path).unwrap_or("text");
                    self.editor.update(cx, |state, cx| {
                        state.set_highlighter(language, cx);
                        state.set_value(text, window, cx);
                    });
                    *self.shown.borrow_mut() = to.path.clone();
                }
                Err(error) => {
                    self.status = error.to_string();
                    return;
                }
            }
        }
        let at = Position::new(to.line as u32, to.column as u32);
        self.editor
            .update(cx, |state, cx| state.set_cursor_position(at, window, cx));
        self.location = to;
        self.status = format!(
            "{}:{}",
            self.location.path.display(),
            self.location.line + 1
        );
        window.set_window_title(&self.title());
    }

    /// The cursor's location in the shown file.
    fn here(&self, cx: &App) -> Location {
        let at = self.editor.read(cx).cursor_position();
        Location {
            path: self.location.path.clone(),
            line: at.line as usize,
            column: at.character as usize,
        }
    }

    /// Goes to `to`, remembering the cursor's location to go back to.
    pub fn navigate(&mut self, to: Location, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.here(cx);
        self.show(to, window, cx);
        self.back.push(here);
        self.forward.clear();
    }

    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(to) = self.back.pop() {
            let here = self.here(cx);
            self.show(to, window, cx);
            self.forward.push(here);
        }
    }

    pub fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(to) = self.forward.pop() {
            let here = self.here(cx);
            self.show(to, window, cx);
            self.back.push(here);
        }
    }
}

/// Shows a definition the editor follows: in `view`, after the editor's update ends.
fn follow(
    view: WeakEntity<CodeView>,
    params: &ShowDocumentParams,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(path) = path_of(&params.uri) else {
        return false;
    };
    let at = params.selection.map(|r| r.start).unwrap_or_default();
    let to = Location {
        path,
        line: at.line as usize,
        column: at.character as usize,
    };
    window.defer(cx, move |window, cx| {
        let _ = view.update(cx, |view, cx| {
            view.navigate(to, window, cx);
            cx.notify();
        });
    });
    true
}

impl Render for CodeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (bg, fg, border, muted) = (
            theme.background,
            theme.foreground,
            theme.border,
            theme.muted_foreground,
        );
        v_flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .key_context(crate::CODE_CONTEXT)
            .on_action(cx.listener(|this, _: &GoBack, window, cx| {
                this.go_back(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &GoForward, window, cx| {
                this.go_forward(window, cx);
                cx.notify();
            }))
            .child(
                h_flex()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(border)
                    .text_color(muted)
                    .child(self.title()),
            )
            .child(
                div().flex_1().min_h_0().child(
                    Editor::new(&self.editor)
                        .h(gpui::relative(1.0))
                        .readonly(true),
                ),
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

/// Opens a window on `location` in revision `rev` of `repo`.
pub fn open(
    repo: Repo,
    rev: Option<String>,
    location: Location,
    cx: &mut App,
) -> anyhow::Result<(gpui::AnyWindowHandle, Entity<CodeView>)> {
    crate::open_window("detente", cx, move |window, cx| {
        CodeView::new(repo, rev, location, window, cx)
    })
}
