//! Going on in programs of the user's own (WORKSP-19): the shown file in their editor, and a
//! terminal in a folder.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use detente_core::{editor, terminal};
use gpui::{AppContext as _, Context};

use crate::start_agent::Terminal;
use crate::workspace::{View, Workspace};

/// Runs a command in a directory.
type RunFn = dyn Fn(&Path, &str) -> Result<(), String> + Send + Sync;

/// What runs an editor that has a window of its own. The system's shell; another in tests.
#[derive(Clone)]
pub struct Editors(pub Arc<RunFn>);

impl gpui::Global for Editors {}

impl Default for Editors {
    fn default() -> Self {
        Editors(Arc::new(editor::run))
    }
}

/// A file and line the user is at.
struct At {
    file: PathBuf,
    line: usize,
    /// What the other editor has otherwise than it shows here, if anything.
    otherwise: Option<&'static str>,
}

impl Workspace {
    /// The file on disk of the active view, and the line its cursor is on.
    fn at_on_disk(&self, cx: &gpui::App) -> Result<At, String> {
        const OF_A_REVISION: &str = "opened as it is in the work tree, not the revision shown here";
        let (root, path, line, otherwise) = match self.active_view() {
            Some(View::Code(code)) => {
                let code = code.read(cx);
                let path = code.location.path.clone();
                if crate::code::log_of(&path).is_some() {
                    return Err("a job's log is not a file".into());
                }
                let line = code.editor.read(cx).cursor_position().line as usize + 1;
                let otherwise = match (&code.rev, code.modified(cx)) {
                    (Some(_), _) => Some(OF_A_REVISION),
                    (None, true) => Some("opened as it was saved, without the edits made here"),
                    (None, false) => None,
                };
                (code.repo().root().to_path_buf(), path, line, otherwise)
            }
            Some(View::Diff(diff)) => {
                let diff = diff.read(cx);
                let (path, line) = match diff.new_line_at_cursor() {
                    Some((path, line)) => (path, line + 1),
                    None => (diff.path().to_path_buf(), 1),
                };
                let otherwise = diff.rev.as_ref().map(|_| OF_A_REVISION);
                (diff.repo().root().to_path_buf(), path, line, otherwise)
            }
            Some(View::Conflicts(conflicts)) => {
                let conflicts = conflicts.read(cx);
                let root = conflicts.repo().map(|repo| repo.root().to_path_buf());
                (root.unwrap_or_default(), conflicts.path(), 1, None)
            }
            _ => return Err("no file is shown".into()),
        };
        let file = root.join(&path);
        match file.is_file() {
            true => Ok(At {
                file,
                line,
                otherwise,
            }),
            false => Err(format!("{} is not in the work tree", path.display())),
        }
    }

    /// Opens the shown file in the user's editor, at the cursor's line (`OpenInEditor`).
    pub(crate) fn edit_elsewhere(&mut self, cx: &mut Context<Self>) {
        match self.at_on_disk(cx) {
            Ok(at) => {
                if self.edit_path(&at.file, at.line, cx)
                    && let Some(otherwise) = at.otherwise
                {
                    self.tell(otherwise, cx);
                }
            }
            Err(error) => self.tell(error, cx),
        }
    }

    /// Opens `file` in the user's editor at `line` (1-based), in a terminal when it has no window
    /// of its own. Returns whether there is an editor.
    pub(crate) fn edit_path(&mut self, file: &Path, line: usize, cx: &mut Context<Self>) -> bool {
        let settings = crate::settings::settings(cx);
        let usual = ["VISUAL", "EDITOR"].map(|name| std::env::var(name).ok());
        let editor = match editor::chosen(&settings.editor, &usual) {
            Ok(editor) => editor,
            Err(error) => {
                self.tell(error, cx);
                return false;
            }
        };
        let opening = editor::opening(&editor, file, line);
        // An editor that shows a folder's files shows the repository's.
        let dir = (self
            .tree_repository(cx)
            .filter(|root| file.starts_with(root)))
        .or_else(|| file.parent().map(Path::to_path_buf))
        .unwrap_or_default();
        if opening.terminal {
            self.in_terminal(terminal::once(&dir, &opening.command), cx);
            return true;
        }
        let run = cx.default_global::<Editors>().clone();
        self.run_outside(cx, move || (run.0)(&dir, &opening.command));
        true
    }

    /// Opens a terminal in the directory `dir`.
    pub(crate) fn open_terminal(&mut self, dir: &Path, cx: &mut Context<Self>) {
        self.in_terminal(terminal::shell(dir), cx);
    }

    /// Opens the terminal of the settings running `script`.
    fn in_terminal(&mut self, script: String, cx: &mut Context<Self>) {
        let chosen = crate::settings::settings(cx).agent.terminal.clone();
        let open = cx.default_global::<Terminal>().clone();
        self.run_outside(cx, move || (open.0)(&chosen, &script));
    }

    /// Starts a program off the UI thread with `start`, and says why when it does not.
    fn run_outside(
        &mut self,
        cx: &mut Context<Self>,
        start: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) {
        let starting = cx.background_spawn(async move { start() });
        cx.spawn(async move |this, cx| {
            if let Err(error) = starting.await {
                let _ = this.update(cx, |this, cx| this.tell(error, cx));
            }
        })
        .detach();
    }
}
