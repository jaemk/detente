//! The work trees' language servers in the code view (ARCH-4, NAVIGA-8): started when one of
//! their files is shown, asked for definitions, references, and hovers, with `git grep` when
//! none answers.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use detente_core::lsp::{Client, Problem, Servers};
use detente_core::navigate::Location;
use gpui::component::input::{HoverProvider, Rope};
use gpui::{App, AppContext, Global, Task, Window};
use lsp_types::DiagnosticSeverity;

/// How long a definition or reference request waits for the server before searching instead.
pub const WAIT: Duration = Duration::from_secs(5);

/// How long a hover waits for the server.
const HOVER_WAIT: Duration = Duration::from_secs(3);

/// The app's language servers. Without it, as in tests that do not set one, none are used.
pub struct LanguageServers(pub Arc<Servers>);

impl Global for LanguageServers {}

/// Starts language servers as the settings say, from now on.
pub fn init(cx: &mut App) {
    let settings = crate::settings::settings(cx).lsp;
    cx.set_global(LanguageServers(Arc::new(Servers::new(settings))));
}

/// The app's language servers, if it uses any.
pub fn servers(cx: &App) -> Option<Arc<Servers>> {
    cx.try_global::<LanguageServers>().map(|s| s.0.clone())
}

/// Starts the server for `path` in the work tree at `root` in the background, unless it is
/// running, starting, or did not start; a failure is logged.
pub fn start(root: &Path, path: &Path, cx: &App) {
    if let Some(servers) = servers(cx) {
        servers.start(root, path, |started| {
            if let Err(error) = started {
                log::warn!("language server not started: {error}");
            }
        });
    }
}

/// The running server for `path` in the work tree at `root`.
pub fn running(root: &Path, path: &Path, cx: &App) -> Option<Arc<Client>> {
    servers(cx)?.running(root, path)
}

/// The diagnostics the running servers of the work tree at `root` published, sorted by place;
/// none when no server runs (NAVIGA-10).
pub fn problems(root: &Path, cx: &App) -> Option<Vec<Problem>> {
    let clients = servers(cx)?.clients(root);
    if clients.is_empty() {
        return None;
    }
    let mut problems: Vec<Problem> = clients.iter().flat_map(|c| c.problems()).collect();
    problems.sort_by(|a, b| a.location.cmp(&b.location));
    Some(problems)
}

/// A problem as the picker lists it: its severity and the first line of its message.
pub fn problem_label(problem: &Problem) -> String {
    let message = problem.message.lines().next().unwrap_or_default();
    format!("{}: {message}", severity_name(problem.severity))
}

/// How a severity is named.
pub fn severity_name(severity: Option<DiagnosticSeverity>) -> &'static str {
    match severity {
        Some(DiagnosticSeverity::ERROR) => "error",
        Some(DiagnosticSeverity::WARNING) => "warning",
        Some(DiagnosticSeverity::HINT) => "hint",
        _ => "info",
    }
}

/// How severe a severity is, most first: errors, warnings, information, hints.
pub fn severity_rank(severity: Option<DiagnosticSeverity>) -> u8 {
    match severity {
        Some(DiagnosticSeverity::ERROR) => 0,
        Some(DiagnosticSeverity::WARNING) => 1,
        Some(DiagnosticSeverity::HINT) => 3,
        _ => 2,
    }
}

/// How a severity is colored.
pub fn severity_color(severity: Option<DiagnosticSeverity>, cx: &App) -> gpui::Hsla {
    use gpui::component::ActiveTheme;
    let theme = cx.theme();
    match severity {
        Some(DiagnosticSeverity::ERROR) => theme.danger,
        Some(DiagnosticSeverity::WARNING) => theme.warning,
        Some(DiagnosticSeverity::HINT) => theme.muted_foreground,
        _ => theme.info,
    }
}

/// How many problems there are, and of them errors and warnings: `3 problems: 1 error, 2
/// warnings`.
pub fn problem_counts(problems: &[Problem]) -> String {
    let count = |severity| {
        problems
            .iter()
            .filter(|p| p.severity == Some(severity))
            .count()
    };
    let plural = |n: usize, what: &str| match n {
        1 => format!("1 {what}"),
        n => format!("{n} {what}s"),
    };
    let (errors, warnings) = (
        count(DiagnosticSeverity::ERROR),
        count(DiagnosticSeverity::WARNING),
    );
    let mut parts = Vec::new();
    if errors > 0 {
        parts.push(plural(errors, "error"));
    }
    if warnings > 0 {
        parts.push(plural(warnings, "warning"));
    }
    match parts.is_empty() {
        true => plural(problems.len(), "problem"),
        false => format!(
            "{}: {}",
            plural(problems.len(), "problem"),
            parts.join(", ")
        ),
    }
}

/// What to ask a server about a symbol.
#[derive(Clone, Copy)]
pub enum Ask {
    Definitions,
    References,
}

/// What `client` answers to `ask` about the symbol at byte `offset` of `path` (holding
/// `text`), when it finds some; none when it finds none, fails, or takes longer than [`WAIT`],
/// to search instead. Blocks.
pub fn ask(
    client: Option<Arc<Client>>,
    ask: Ask,
    path: &Path,
    text: &str,
    offset: usize,
) -> Option<Vec<Location>> {
    let client = client?;
    let found = match ask {
        Ask::Definitions => client.definitions(path, text, offset, WAIT),
        Ask::References => client.references(path, text, offset, WAIT),
    };
    match found {
        Ok(found) if !found.is_empty() => Some(found),
        Ok(_) => None,
        Err(error) => {
            log::debug!("language server: {error}");
            None
        }
    }
}

/// Hovers from the work tree's server (NAVIGA-7).
pub struct Hovers {
    pub root: PathBuf,
    /// The file shown.
    pub path: Rc<RefCell<PathBuf>>,
}

impl HoverProvider for Hovers {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Option<lsp_types::Hover>>> {
        let path = self.path.borrow().clone();
        let Some(client) = running(&self.root, &path, cx) else {
            return Task::ready(Ok(None));
        };
        let text = text.to_string();
        cx.background_spawn(async move {
            Ok(client
                .hover(&path, &text, offset, HOVER_WAIT)
                .unwrap_or_else(|error| {
                    log::debug!("language server: {error}");
                    None
                }))
        })
    }
}
