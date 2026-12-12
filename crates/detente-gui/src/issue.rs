//! An issue read in the list panel (REVIEW-1): its description and comments as Markdown, and a
//! box to comment, so it needs no browser.

use detente_core::github::{self, Event, Issue};
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{InputEvent, Textarea, TextareaState};
use gpui::component::text::TextView;
use gpui::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui::{AnyElement, Context, Entity, Window, div, prelude::*};

use crate::diff::GitHub;
use crate::workspace::Workspace;

/// The issue shown in the list panel.
pub struct ShownIssue {
    pub number: u64,
    /// The issue, once read.
    pub issue: Option<Issue>,
    /// Whether it is being read.
    pub loading: bool,
    /// Whether a comment is being posted.
    pub posting: bool,
    /// Why it could not be read, or a comment not posted.
    pub error: Option<String>,
    /// The box a comment is written in.
    pub reply: Entity<TextareaState>,
}

impl Workspace {
    /// Shows issue `number` of the listed repository in the list panel, reading it.
    pub fn open_issue(&mut self, number: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        let reply = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 8)
                .placeholder("Comment")
        });
        cx.observe(&reply, |_, _, cx| cx.notify()).detach();
        // The box takes secondary-enter: it posts the comment.
        cx.subscribe_in(&reply, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter {
                secondary: true, ..
            } = event
            {
                this.post_issue_comment(window, cx);
            }
        })
        .detach();
        list.issue = Some(ShownIssue {
            number,
            issue: None,
            loading: false,
            posting: false,
            error: None,
            reply,
        });
        self.read_issue(cx);
    }

    /// Reads the shown issue again, off the UI thread.
    pub fn read_issue(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        let root = list.repo.root().to_path_buf();
        let Some(shown) = list.issue.as_mut() else {
            return;
        };
        shown.loading = true;
        shown.error = None;
        let number = shown.number;
        let connect = cx.default_global::<GitHub>().clone();
        let read =
            cx.background_spawn(async move { github::issue(&root, number, &mut connect.0()?) });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                let Some(shown) = this.shown_issue(number) else {
                    return;
                };
                shown.loading = false;
                match read {
                    Ok(issue) => shown.issue = Some(issue),
                    Err(error) => shown.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Goes back from the shown issue to the list.
    pub fn close_issue(&mut self, cx: &mut Context<Self>) {
        if let Some(list) = self.pull_list.as_mut() {
            list.issue = None;
        }
        cx.notify();
    }

    /// Posts what is written in the shown issue's box as a comment, adding it below the others
    /// and emptying the box once GitHub has it.
    pub fn post_issue_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.pull_list.as_mut().and_then(|l| l.issue.as_mut()) else {
            return;
        };
        let body = shown.reply.read(cx).value().trim().to_owned();
        let Some(issue) = shown.issue.as_ref() else {
            return;
        };
        if body.is_empty() || shown.posting {
            return;
        }
        shown.posting = true;
        shown.error = None;
        let (id, number) = (issue.id.clone(), shown.number);
        let connect = cx.default_global::<GitHub>().clone();
        let posted = cx.background_spawn(async move { connect.0()?.add_comment(&id, &body) });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let posted = posted.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(shown) = this.shown_issue(number) else {
                    return;
                };
                shown.posting = false;
                match posted {
                    Ok(comment) => {
                        if let Some(issue) = shown.issue.as_mut() {
                            issue.comments.push(comment);
                        }
                        shown
                            .reply
                            .update(cx, |state, cx| state.set_value("", window, cx));
                    }
                    Err(error) => shown.error = Some(format!("not posted: {error}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The shown issue, while it is issue `number`.
    fn shown_issue(&mut self, number: u64) -> Option<&mut ShownIssue> {
        self.pull_list
            .as_mut()
            .and_then(|l| l.issue.as_mut())
            .filter(|shown| shown.number == number)
    }

    /// The list panel's view of the shown issue.
    pub(crate) fn issue_panel(&self, shown: &ShownIssue, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger, success, tint, border) = (
            theme.muted_foreground,
            theme.danger,
            theme.success,
            theme.sidebar,
            theme.border,
        );
        let url = shown.issue.as_ref().map(|issue| issue.url.clone());
        let header = h_flex()
            .justify_between()
            .text_sm()
            .text_color(muted)
            .child(
                Button::new("issue-back")
                    .ghost()
                    .xsmall()
                    .label("< Issues")
                    .on_click(cx.listener(|this, _, _, cx| this.close_issue(cx))),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new("issue-refresh")
                            .ghost()
                            .xsmall()
                            .label(if shown.loading { "Reading" } else { "Refresh" })
                            .on_click(cx.listener(|this, _, _, cx| this.read_issue(cx))),
                    )
                    .children(url.map(|url| {
                        Button::new("issue-github")
                            .ghost()
                            .xsmall()
                            .label("GitHub")
                            .on_click(move |_, _, cx| cx.open_url(&url))
                    })),
            );
        let mut body = v_flex().gap_2().child(header);
        if let Some(issue) = &shown.issue {
            let state = div()
                .text_color(if issue.state == "open" {
                    success
                } else {
                    muted
                })
                .child(issue.state.clone());
            let mut about = format!(
                "#{} opened by {} on {}",
                issue.number,
                issue.author.as_deref().unwrap_or("someone"),
                date(&issue.created_at)
            );
            if !issue.labels.is_empty() {
                about.push_str(&format!(", labels: {}", issue.labels.join(", ")));
            }
            if !issue.assignees.is_empty() {
                about.push_str(&format!(", assigned to {}", issue.assignees.join(", ")));
            }
            let card = |id: (&'static str, usize), who: String, text: String| {
                v_flex()
                    .gap_1()
                    .p_2()
                    .bg(tint)
                    .border_1()
                    .border_color(border)
                    .rounded_md()
                    .child(div().text_xs().text_color(muted).child(who))
                    .child(TextView::markdown(id, text))
            };
            body = body
                .child(
                    h_flex()
                        .gap_2()
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(state)
                        .child(issue.title.clone()),
                )
                .child(div().text_xs().text_color(muted).child(about))
                .child(card(
                    ("issue-body", issue.number as usize),
                    "Description".into(),
                    if issue.body.is_empty() {
                        "_No description._".into()
                    } else {
                        issue.body.clone()
                    },
                ))
                .children(issue.comments.iter().enumerate().filter_map(|(i, item)| {
                    let Event::Comment { body, .. } = &item.event else {
                        return None;
                    };
                    let who = format!(
                        "{} on {}",
                        item.actor.as_deref().unwrap_or("someone"),
                        date(&item.at)
                    );
                    Some(card(("issue-comment", i), who, body.clone()))
                }))
                .child(Textarea::new(&shown.reply))
                .child(
                    h_flex().justify_end().child(
                        Button::new("issue-comment")
                            .small()
                            .label(if shown.posting { "Posting" } else { "Comment" })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.post_issue_comment(window, cx)
                            })),
                    ),
                );
        } else if shown.loading {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(format!("reading #{}...", shown.number)),
            );
        }
        body.children(
            shown
                .error
                .clone()
                .map(|error| div().text_xs().text_color(danger).child(error)),
        )
        .into_any_element()
    }
}

/// The day of an RFC 3339 time: `2026-12-12`.
fn date(at: &str) -> &str {
    at.get(..10).unwrap_or(at)
}
