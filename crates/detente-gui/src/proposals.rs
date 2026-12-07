//! Patches an agent proposes (AGENT-7): each shown as a diff of the work tree before and after
//! it, with a side panel to accept (applying it with `git apply`) or reject it.

use detente_core::command::{Outcome, ProposalStatus};
use detente_core::git::Repo;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, h_flex, v_flex};
use gpui::{AnyElement, Context, Window, div, prelude::*};

use crate::workspace::Workspace;

/// A patch proposed in a window.
pub struct Proposing {
    /// Unique within the window.
    pub id: u64,
    pub repo: Repo,
    pub patch: String,
    pub title: Option<String>,
    /// The diff view showing it, closed once it is decided.
    pub view: u64,
    /// How many files it changes.
    pub files: usize,
    pub status: ProposalStatus,
    /// Why accepting it last failed.
    pub error: Option<String>,
}

impl Workspace {
    /// Shows `patch` against `repo`'s work tree as a diff in the focused pane. Returns the
    /// proposal's id and the diff view's.
    pub fn propose(
        &mut self,
        repo: Repo,
        patch: String,
        title: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(u64, u64), String> {
        if patch.trim().is_empty() {
            return Err("the patch is empty".into());
        }
        let (base, proposed) = repo.patch_trees(&patch).map_err(|e| e.to_string())?;
        if base == proposed {
            return Err("the patch changes nothing".into());
        }
        let files = repo.patch_paths(&patch).map_err(|e| e.to_string())?.len();
        let view = self.open_diff(repo.clone(), None, base, Some(proposed), None, window, cx)?;
        if let Some(diff) = self.diff(view) {
            let label = title
                .clone()
                .map_or("proposed patch".to_string(), |t| format!("proposed: {t}"));
            diff.update(cx, |diff, cx| {
                diff.label = Some(label);
                cx.notify();
            });
        }
        let id = self.next_proposal;
        self.next_proposal += 1;
        self.proposals.push(Proposing {
            id,
            repo,
            patch,
            title,
            view,
            files,
            status: ProposalStatus::Pending,
            error: None,
        });
        cx.notify();
        Ok((id, view))
    }

    fn proposing(&mut self, id: u64) -> Result<&mut Proposing, String> {
        self.proposals
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or(format!("no proposal {id}"))
    }

    /// Where proposal `id` stands.
    pub fn proposal(&self, id: u64) -> Result<Outcome, String> {
        let p = self
            .proposals
            .iter()
            .find(|p| p.id == id)
            .ok_or(format!("no proposal {id}"))?;
        Ok(Outcome::Proposal {
            proposal: id,
            status: p.status,
            error: p.error.clone(),
        })
    }

    /// Decides pending proposal `id`: `Accepted` applies it to the work tree first, and stays
    /// pending with the error when that fails. Its diff view closes once it is decided.
    pub fn decide(
        &mut self,
        id: u64,
        status: ProposalStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Outcome, String> {
        let p = self.proposing(id)?;
        if p.status != ProposalStatus::Pending {
            return self.proposal(id);
        }
        if status == ProposalStatus::Accepted
            && let Err(error) = p.repo.apply_patch(&p.patch)
        {
            p.error = Some(error.to_string());
            cx.notify();
            return self.proposal(id);
        }
        p.status = status;
        p.error = None;
        let view = p.view;
        if self.tabs().any(|t| t.id == view)
            && let Err(error) = self.close(view, window, cx)
        {
            log::warn!("{error}");
        }
        cx.notify();
        self.proposal(id)
    }

    /// The panel of the oldest pending proposal, if there is one.
    pub(crate) fn proposal_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self
            .proposals
            .iter()
            .find(|p| p.status == ProposalStatus::Pending)?;
        let id = p.id;
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let pending = self
            .proposals
            .iter()
            .filter(|p| p.status == ProposalStatus::Pending)
            .count();
        let files = match p.files {
            1 => "1 file".to_string(),
            n => format!("{n} files"),
        };
        let accept = cx.listener(move |this, _, window, cx| {
            if let Err(error) = this.decide(id, ProposalStatus::Accepted, window, cx) {
                log::warn!("{error}");
            }
        });
        let reject = cx.listener(move |this, _, window, cx| {
            if let Err(error) = this.decide(id, ProposalStatus::Rejected, window, cx) {
                log::warn!("{error}");
            }
        });
        let view = p.view;
        Some(
            v_flex()
                .id("proposal")
                .flex_none()
                .gap_2()
                .p_3()
                .child(
                    h_flex()
                        .justify_between()
                        .text_sm()
                        .text_color(muted)
                        .child("Proposed patch")
                        .when(pending > 1, |d| d.child(format!("1 of {pending}"))),
                )
                .children(p.title.clone().map(|t| div().child(t)))
                .child(div().text_xs().text_color(muted).child(files))
                .children(
                    p.error
                        .clone()
                        .map(|e| div().text_xs().text_color(danger).child(e)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("accept-patch")
                                .primary()
                                .label("Accept")
                                .on_click(accept),
                        )
                        .child(
                            Button::new("reject-patch")
                                .ghost()
                                .label("Reject")
                                .on_click(reject),
                        )
                        .child(Button::new("show-patch").ghost().label("Show").on_click(
                            cx.listener(move |this, _, window, cx| {
                                if let Err(error) = this.focus_view(Some(view), None, window, cx) {
                                    log::info!("{error}");
                                }
                            }),
                        )),
                )
                .into_any_element(),
        )
    }
}
