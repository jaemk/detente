//! A language server on a pull request's code, checked out in a hidden work tree (NAVIGA-8).

use std::path::PathBuf;

use detente_core::lsp::State;
use gpui::{Context, PromptLevel, Window};

use super::DiffView;

/// The language server on the shown pull request's code.
#[derive(Default)]
pub struct PullServer {
    /// Whether the user asked for it: it follows the pull request's head until they stop it.
    wanted: bool,
    /// Whether a commit is being checked out for it.
    reading: bool,
    /// The commit held for it (see [`crate::hidden::hold`]).
    held: Option<String>,
    /// The program of the shown file's server and where it is, as last read.
    state: Option<(String, State)>,
}

impl PullServer {
    /// The program of the shown file's server and where it is; none for a file with no server.
    pub fn state(&self) -> Option<&(String, State)> {
        self.state.as_ref()
    }

    /// Whether the user asked for it and did not stop it.
    pub fn wanted(&self) -> bool {
        self.wanted
    }

    /// The commit it reads, once that is checked out.
    pub fn commit(&self) -> Option<&str> {
        self.held.as_deref()
    }
}

impl DiffView {
    /// Whether the pull request's commits are still being fetched.
    pub(crate) fn commits_awaited(&self) -> bool {
        self.pr.opening.is_some()
    }

    /// The directory the language servers read the diff's new version in: the work tree, or
    /// the hidden tree of the pull request's head.
    pub(super) fn server_root(&self, cx: &gpui::App) -> Option<PathBuf> {
        crate::hidden::root(&self.repo, self.rev.as_deref(), cx)
    }

    /// Starts the language server on the pull request's code, or stops it. Someone else's code is
    /// asked about first: a server may run what it reads.
    pub fn toggle_pull_server(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        if self.pr.server.wanted {
            self.stop_pull_server(cx);
            self.pr.actions_open = false;
            self.say_done("the language server on the pull request is stopped", cx);
            return Ok(());
        }
        if !crate::settings::settings(cx).lsp.enabled {
            return Err("language servers are off in the settings".into());
        }
        if self.commits_awaited() {
            return Err("the pull request's commits are not here yet".into());
        }
        if pull.viewer_is_author {
            self.start_pull_server(cx);
            return Ok(());
        }
        let from = match &pull.author {
            Some(author) => format!("{author}'s code"),
            None => "the pull request's code".to_owned(),
        };
        let detail = format!(
            "A language server can run what it reads: rust-analyzer runs build scripts and \
             macros. Start it only on code you trust. It reads {from} in a copy beside your work \
             tree, and what is pushed while the pull request is open here."
        );
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Start a language server on #{}?", pull.number),
            Some(&detail),
            &["Start", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| this.start_pull_server(cx));
            }
        })
        .detach();
        Ok(())
    }

    fn start_pull_server(&mut self, cx: &mut Context<Self>) {
        if self.pr.server.wanted {
            return;
        }
        self.pr.server.wanted = true;
        self.pr.sync_error = None;
        self.pr.actions_open = false;
        if !std::mem::replace(&mut self.polls_server, true) {
            self.poll_server(cx);
        }
        self.follow_head(cx);
        cx.notify();
    }

    /// Stops the language server on the pull request and removes its copy of the code.
    pub(super) fn stop_pull_server(&mut self, cx: &mut gpui::App) {
        self.pr.server.wanted = false;
        self.problems.clear();
        self.problems_from = None;
        self.pr.server.state = None;
        self.close_in_server(cx);
        // One being checked out is let go of once it is.
        if let Some(held) = self.pr.server.held.take() {
            crate::hidden::release(self.repo.root(), &held, cx);
        }
    }

    /// Has the pull request's language server read its head, when it reads another commit.
    pub(super) fn follow_head(&mut self, cx: &mut Context<Self>) {
        let Some(head) = self.pull.as_ref().map(|p| p.head_oid.clone()) else {
            return;
        };
        let server = &self.pr.server;
        if !server.wanted || server.reading || server.held.as_ref() == Some(&head) {
            return;
        }
        self.close_in_server(cx);
        self.pr.server.reading = true;
        let from = self.pr.server.held.take();
        let first = from.is_none();
        let held = crate::hidden::hold(&self.repo, &head, from, cx);
        let repo = self.repo.root().to_owned();
        cx.spawn(async move |this, cx| {
            let held = held.await;
            let here = held.is_ok();
            let shown = this.update(cx, |this, cx| {
                let server = &mut this.pr.server;
                server.reading = false;
                match held {
                    Ok(()) => {
                        server.held = Some(head.clone());
                        if !server.wanted {
                            this.stop_pull_server(cx);
                            return;
                        }
                        this.start_server(cx);
                        if first {
                            let what = "the language server reads the pull request's code";
                            this.say_done(what, cx);
                        }
                        // The head moved meanwhile.
                        this.follow_head(cx);
                    }
                    Err(error) => {
                        server.wanted = false;
                        this.pr.sync_error =
                            Some(format!("could not start the language server: {error}"));
                    }
                }
                cx.notify();
            });
            if shown.is_err() && here {
                cx.update(|cx| crate::hidden::release(&repo, &head, cx));
            }
        })
        .detach();
    }

    /// Starts the shown file's language server where the diff's new version is read, if it is.
    pub(super) fn start_server(&self, cx: &mut Context<Self>) {
        if let Some(root) = self.server_root(cx)
            && let Some(file) = self.files.get(self.selected)
        {
            crate::lsp::start(&root, &file.path, cx);
        }
    }

    /// Reads where the shown file's server on the pull request is, drawing again when that
    /// changed.
    fn read_server_state(&mut self, cx: &mut Context<Self>) {
        let state = (self.server_root(cx).filter(|_| self.pr.server.wanted))
            .zip(self.files.get(self.selected))
            .and_then(|(root, file)| crate::lsp::state(&root, &file.path, cx));
        if self.pr.server.state != state {
            self.pr.server.state = state;
            cx.notify();
        }
    }

    /// Closes the file the view gave a language server, if it did.
    pub(super) fn close_in_server(&mut self, cx: &mut gpui::App) {
        if let Some((root, path)) = self.lsp_opened.take() {
            crate::lsp::close(&root, &path, cx);
        }
    }

    /// Reads what the language server publishes of the shown file while the view is in front.
    pub(super) fn poll_server(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(super::LSP_POLL).await;
                let alive = this.update(cx, |this, cx| {
                    if this.in_front.get() {
                        this.read_server_state(cx);
                        this.check_diagnostics(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
}
