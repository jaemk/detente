//! Findings an agent adds to a workspace window (AGENT-6): a side panel listing them by
//! severity, where selecting one shows its code, its Markdown body, and the user's triage.

use detente_core::command::{Finding, FindingState, Severity, Triage};
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Textarea, TextareaState};
use gpui::component::text::TextView;
use gpui::component::{ActiveTheme, h_flex, v_flex};
use gpui::{AnyElement, App, Context, Entity, Window, div, prelude::*};

use crate::workspace::Workspace;

/// A finding in a window and the user's triage of it.
pub struct Found {
    /// Unique within the window.
    pub id: u64,
    pub finding: Finding,
    pub status: Triage,
    /// The comment, saved from the comment box when the user selects another finding.
    pub comment: Option<String>,
}

impl Workspace {
    /// Adds `findings` to the window. Their paths are relative to their repository, and diff
    /// findings' `base` is set. Returns them with their ids.
    pub fn add_findings(
        &mut self,
        findings: Vec<Finding>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Vec<FindingState>, String> {
        if findings.is_empty() {
            return Err("no findings to add".into());
        }
        if self.finding_comment.is_none() {
            let comment = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 6)
                    .placeholder("Comment on this finding")
            });
            cx.observe(&comment, |_, _, cx| cx.notify()).detach();
            self.finding_comment = Some(comment);
        }
        let mut added = Vec::new();
        for finding in findings {
            let id = self.next_finding;
            self.next_finding += 1;
            self.findings.push(Found {
                id,
                finding,
                status: Triage::Open,
                comment: None,
            });
            added.push(id);
        }
        cx.notify();
        let states = self.finding_states(cx);
        Ok(states
            .into_iter()
            .filter(|s| added.contains(&s.id))
            .collect())
    }

    /// The window's findings, oldest first, with the comment being written on the one selected.
    pub fn finding_states(&self, cx: &App) -> Vec<FindingState> {
        self.findings
            .iter()
            .map(|f| FindingState {
                id: f.id,
                finding: f.finding.clone(),
                status: f.status,
                comment: match (&self.finding_comment, self.selected_finding == Some(f.id)) {
                    (Some(comment), true) => written(comment, cx),
                    _ => f.comment.clone(),
                },
            })
            .collect()
    }

    fn found(&mut self, id: u64) -> Result<&mut Found, String> {
        self.findings
            .iter_mut()
            .find(|f| f.id == id)
            .ok_or(format!("no finding {id}"))
    }

    /// Changes the given fields of finding `id`. Returns it.
    pub fn update_finding(
        &mut self,
        id: u64,
        severity: Option<Severity>,
        title: Option<String>,
        body: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<FindingState, String> {
        let found = self.found(id)?;
        if let Some(severity) = severity {
            found.finding.severity = severity;
        }
        if let Some(title) = title {
            found.finding.title = title;
        }
        if let Some(body) = body {
            found.finding.body = body;
        }
        cx.notify();
        self.finding_states(cx)
            .into_iter()
            .find(|s| s.id == id)
            .ok_or(format!("no finding {id}"))
    }

    /// Selects finding `id` (or, when it is selected, deselects it), keeping the comment
    /// written on the one left, and shows its code.
    pub fn select_finding(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.found(id)?;
        let comment = self.finding_comment.clone().ok_or("no findings")?;
        if let Some(left) = self.selected_finding {
            let text = written(&comment, cx);
            self.found(left)?.comment = text;
        }
        if self.selected_finding == Some(id) {
            self.selected_finding = None;
            cx.notify();
            return Ok(());
        }
        self.selected_finding = Some(id);
        let found = self.found(id)?;
        let text = found.comment.clone().unwrap_or_default();
        let place = found.finding.place.clone();
        comment.update(cx, |state, cx| state.set_value(text, window, cx));
        if let Err(error) = self.show_place(place, window, cx) {
            log::warn!("could not show finding {id}: {error}");
        }
        cx.notify();
        Ok(())
    }

    /// Sets finding `id`'s triage to `status`, or back to open when it already is.
    pub fn triage(
        &mut self,
        id: u64,
        status: Triage,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let found = self.found(id)?;
        found.status = if found.status == status {
            Triage::Open
        } else {
            status
        };
        cx.notify();
        Ok(())
    }

    /// Sets finding `id`'s triage to `status` and its comment to `comment`, as a tour of
    /// findings does. A selected finding is deselected, its comment box giving way.
    pub(crate) fn set_triage(
        &mut self,
        id: u64,
        status: Triage,
        comment: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let found = self.found(id)?;
        found.status = status;
        found.comment = comment;
        if self.selected_finding == Some(id) {
            self.selected_finding = None;
        }
        cx.notify();
        Ok(())
    }

    /// The findings in the list's order: by severity, then oldest first.
    fn listed(&self) -> Vec<&Found> {
        let mut order: Vec<&Found> = self.findings.iter().collect();
        order.sort_by_key(|f| (f.finding.severity, f.id));
        order
    }

    /// Selects the finding `by` places from the selected one in the list's order (the first
    /// or last when none is selected), when there is one.
    pub fn step_finding(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self.listed().iter().map(|f| f.id).collect();
        let at = self
            .selected_finding
            .and_then(|id| ids.iter().position(|&i| i == id));
        let to = match at {
            Some(at) => at as isize + by,
            None if by > 0 => 0,
            None => ids.len() as isize - 1,
        };
        if to >= 0
            && let Some(&id) = ids.get(to as usize)
            && let Err(error) = self.select_finding(id, window, cx)
        {
            log::warn!("{error}");
        }
    }

    /// Sets the selected finding's triage as [`Self::triage`] does, when one is selected.
    pub fn triage_selected(&mut self, status: Triage, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_finding {
            let _ = self.triage(id, status, cx);
        }
    }

    /// The panel listing the window's findings, if there are any.
    pub(crate) fn finding_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.findings.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let (muted, active) = (theme.muted_foreground, theme.list_active);
        let (danger, warning) = (theme.danger, theme.warning);
        let order = self.listed();
        let open = order.iter().filter(|f| f.status == Triage::Open).count();
        let rows = order.into_iter().map(|f| {
            let id = f.id;
            let selected = self.selected_finding == Some(id);
            let (label, color) = match f.finding.severity {
                Severity::High => ("high", danger),
                Severity::Medium => ("medium", warning),
                Severity::Low => ("low", muted),
            };
            let status = match f.status {
                Triage::Open => None,
                Triage::Accepted => Some("accepted"),
                Triage::Dismissed => Some("dismissed"),
            };
            let row = h_flex()
                .id(("finding", id))
                .gap_2()
                .items_start()
                .px_2()
                .py_1()
                .rounded_md()
                .when(selected, |d| d.bg(active))
                .hover(|d| d.bg(active))
                .when(f.status == Triage::Dismissed, |d| d.opacity(0.6))
                .child(
                    div()
                        .w_12()
                        .flex_none()
                        .text_xs()
                        .text_color(color)
                        .child(label),
                )
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .child(f.finding.title.clone())
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(f.finding.place.describe()),
                        ),
                )
                .children(status.map(|s| div().text_xs().text_color(muted).child(s)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Err(error) = this.select_finding(id, window, cx) {
                        log::warn!("{error}");
                    }
                }));
            let detail = selected.then(|| self.finding_detail(f, cx));
            v_flex().gap_1().child(row).children(detail)
        });
        let touring = self.open_tour().is_some();
        Some(
            v_flex()
                .id("findings")
                .flex_1()
                .min_h_0()
                .gap_2()
                .p_3()
                .overflow_y_scroll()
                .child(
                    h_flex()
                        .justify_between()
                        .text_sm()
                        .text_color(muted)
                        .child("Findings")
                        .child(format!("{open} open of {}", self.findings.len())),
                )
                .children(rows)
                .when(open > 0 && !touring, |d| {
                    d.child(
                        h_flex().child(
                            Button::new("tour-findings")
                                .ghost()
                                .label("Tour the open findings")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if let Err(error) = this.tour_findings(window, cx) {
                                        log::warn!("{error}");
                                    }
                                })),
                        ),
                    )
                })
                .into_any_element(),
        )
    }

    /// The selected finding's body, triage buttons, and comment box.
    fn finding_detail(&self, found: &Found, cx: &mut Context<Self>) -> AnyElement {
        let id = found.id;
        let status = found.status;
        let choose = |name: &'static str, label: &'static str, to: Triage| {
            let button =
                Button::new(name)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(error) = this.triage(id, to, cx) {
                            log::warn!("{error}");
                        }
                    }));
            if status == to {
                button.primary()
            } else {
                button.ghost()
            }
        };
        let accept = choose("accept", "Accept", Triage::Accepted);
        let dismiss = choose("dismiss-finding", "Dismiss", Triage::Dismissed);
        v_flex()
            .gap_2()
            .px_2()
            .pb_2()
            .when(!found.finding.body.is_empty(), |d| {
                d.child(TextView::markdown(
                    ("finding-body", id),
                    found.finding.body.clone(),
                ))
            })
            .child(h_flex().gap_2().child(accept).child(dismiss))
            .children(self.finding_comment.as_ref().map(Textarea::new))
            .into_any_element()
    }
}

/// The text written in `comment`, trimmed, when there is any.
fn written(comment: &Entity<TextareaState>, cx: &App) -> Option<String> {
    let text = comment.read(cx).value().trim().to_owned();
    (!text.is_empty()).then_some(text)
}
