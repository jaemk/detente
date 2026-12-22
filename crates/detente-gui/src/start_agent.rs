//! Starting an agent from a window (AGENT-11): the configured command in the system's terminal,
//! at the shown repository, as a named session that holds the window.

use std::path::Path;
use std::sync::Arc;

use detente_core::terminal;
use gpui::{AppContext as _, Context, Window};

use crate::workspace::{Link, Workspace};

/// Opens a terminal (the setting) running a script.
type OpenFn = dyn Fn(&str, &str) -> Result<(), String> + Send + Sync;

/// What opens a terminal. The system's; another in tests.
#[derive(Clone)]
pub struct Terminal(pub Arc<OpenFn>);

impl gpui::Global for Terminal {}

impl Default for Terminal {
    fn default() -> Self {
        Terminal(Arc::new(terminal::open))
    }
}

/// `name`, or `name 2` and so on when it is one of `taken`.
fn free_name(name: &str, taken: &[String]) -> String {
    let free = |name: &String| !taken.contains(name);
    std::iter::once(name.to_owned())
        .chain((2..).map(|n| format!("{name} {n}")))
        .find(free)
        .unwrap_or_default()
}

impl Workspace {
    /// Starts the agent of the settings at the shown repository (`StartAgent`), giving it the
    /// window. One started here before is started again under its name.
    pub fn start_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.tree_repository(cx) else {
            self.tell("no repository is shown", cx);
            return;
        };
        let session = match &self.session {
            Some(held) if matches!(held.link, Link::Connection(_)) => {
                let label = held.label.clone();
                self.tell(format!("agent session \"{label}\" has this window"), cx);
                return;
            }
            Some(held) if held.is_named(&held.label) => held.label.clone(),
            _ => free_name(
                &repository_name(&root),
                &crate::instance::sessions(cx.entity_id(), cx),
            ),
        };
        let settings = crate::settings::settings(cx).agent.clone();
        let script = terminal::script(&root, &session, &settings.command);
        let open = cx.default_global::<Terminal>().clone();
        // Before the terminal opens, so that the agent finds it.
        let before = self.session.clone();
        self.attach(session, Link::Named, window, cx);
        let held = self.session.clone();
        let opening = cx.background_spawn(async move { (open.0)(&settings.terminal, &script) });
        cx.spawn(async move |this, cx| {
            if let Err(error) = opening.await {
                let _ = this.update(cx, |this, cx| {
                    if this.session == held {
                        this.session = before;
                    }
                    this.tell(error, cx);
                });
            }
        })
        .detach();
    }
}

fn repository_name(root: &Path) -> String {
    root.file_name().map_or_else(
        || "agent".into(),
        |name| name.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_name_is_numbered() {
        let taken = ["r".to_string(), "r 2".into()];
        assert_eq!(free_name("r", &[]), "r");
        assert_eq!(free_name("r", &taken[..1]), "r 2");
        assert_eq!(free_name("r", &taken), "r 3");
    }
}
