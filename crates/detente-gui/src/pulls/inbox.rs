//! The Inbox of the For You tab (REVIEW-1): the viewer's unread notifications on GitHub, of every
//! repository.

use std::collections::HashSet;

use detente_core::github::{Client, Notice, Subject};
use gpui::relative;

use super::*;

/// The viewer's unread notifications.
#[derive(Default)]
pub struct Inbox {
    /// Whether the For You tab shows it, not pull requests.
    pub shown: bool,
    pub notices: Vec<Notice>,
    /// Whether GitHub has more than those.
    pub more: bool,
    pub loading: bool,
    /// Why they could not be read, or one not taken out.
    pub error: Option<String>,
    /// The ids of those opened from it: read, and listed until it is read again.
    opened: HashSet<String>,
    id: u64,
}

impl Workspace {
    /// Shows the inbox in the For You tab.
    pub fn show_inbox(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut().filter(|list| !list.inbox.shown) else {
            return;
        };
        list.inbox.shown = true;
        list.cursor = None;
        self.read_inbox(false, cx);
    }

    /// Reads the notifications off the UI thread. A `quiet` read shows nothing of itself, and one
    /// that fails leaves them as they were.
    pub(super) fn read_inbox(&mut self, quiet: bool, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        if quiet && list.inbox.loading {
            return;
        }
        let id = next_read();
        list.inbox.id = id;
        if !quiet {
            list.inbox.loading = true;
            cx.notify();
        }
        let connect = cx.default_global::<GitHub>().clone();
        let root = list.repo.root().to_path_buf();
        let read = crate::busy::read_when(!quiet, "Reading notifications...", cx, async move {
            let host = github::repo_host(&root).unwrap_or_else(|_| github::GITHUB.into());
            connect.0(&host)?.notices()
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                let list = this.pull_list.as_mut().filter(|l| l.inbox.id == id);
                let Some(list) = list else {
                    return;
                };
                list.inbox.loading = false;
                match read {
                    Ok((notices, more)) => {
                        let at = (list.cursor.filter(|_| list.inbox.shown))
                            .and_then(|at| Some((at, list.inbox.notices.get(at)?.id.clone())));
                        if let Some((at, id)) = at {
                            // The keys stay at the notification they were at.
                            list.cursor = (notices.iter().position(|n| n.id == id))
                                .or((!notices.is_empty()).then(|| at.min(notices.len() - 1)));
                        }
                        list.inbox.notices = notices;
                        list.inbox.more = more;
                        list.inbox.error = None;
                        list.inbox.opened.clear();
                    }
                    Err(error) if !quiet => list.inbox.error = Some(error),
                    Err(_) => return,
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens what the notification at `at` is about, here when the app shows it, else in the
    /// browser, and marks it read.
    pub fn open_notice(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        let Some(notice) = list.inbox.notices.get(at).cloned() else {
            return;
        };
        match detente_core::links::shown_here(&notice.url) {
            true => self.open_page(&notice.url, window, cx),
            false => cx.open_url(&notice.url),
        }
        if let Some(list) = self.pull_list.as_mut()
            && list.inbox.opened.insert(notice.id.clone())
        {
            let id = notice.id.clone();
            self.tell_inbox(
                notice,
                move |client| client.read_notice(&id),
                |inbox, notice, _| {
                    inbox.opened.remove(&notice.id);
                },
                cx,
            );
        }
        cx.notify();
    }

    /// Takes the notification at `at` out of the inbox. It is back when GitHub does not.
    pub fn finish_notice(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        if at >= list.inbox.notices.len() {
            return;
        }
        let notice = list.inbox.notices.remove(at);
        let left = list.inbox.notices.len();
        list.cursor = list.cursor.filter(|_| left > 0).map(|c| match c > at {
            true => c - 1,
            false => c.min(left - 1),
        });
        // A read under way that has it still would list it again.
        list.inbox.id = next_read();
        list.inbox.loading = false;
        let id = notice.id.clone();
        self.tell_inbox(
            notice,
            move |client| client.finish_notice(&id),
            move |inbox, notice, error| {
                let at = at.min(inbox.notices.len());
                if inbox.notices.iter().all(|n| n.id != notice.id) {
                    inbox.notices.insert(at, notice);
                }
                inbox.error = Some(error);
            },
            cx,
        );
        cx.notify();
    }

    /// Has GitHub do `what` with `notice`, and the inbox take it back with `undo` when it did not.
    fn tell_inbox(
        &mut self,
        notice: Notice,
        what: impl FnOnce(&mut Client) -> Result<(), String> + Send + 'static,
        undo: impl FnOnce(&mut Inbox, Notice, String) + 'static,
        cx: &mut Context<Self>,
    ) {
        let connect = cx.default_global::<GitHub>().clone();
        let host = notice.repository.host.clone();
        let done = cx.background_spawn(async move { what(&mut connect.0(&host)?) });
        cx.spawn(async move |this, cx| {
            let Err(error) = done.await else { return };
            let _ = this.update(cx, |this, cx| {
                if let Some(list) = this.pull_list.as_mut() {
                    undo(&mut list.inbox, notice, error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The notifications, under the For You tab's choices.
    pub(super) fn draw_inbox<R: IntoElement>(
        &self,
        list: &PullList,
        cursor_at: impl Fn(usize) -> bool,
        reveal: impl Fn(usize) -> Option<R>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let inbox = &list.inbox;
        let muted = cx.theme().muted_foreground;
        let rows = inbox.notices.iter().enumerate().map(|(at, notice)| {
            let (icon, color) = notice_icon(notice, cx);
            let unread = !inbox.opened.contains(&notice.id);
            let name = match notice.number {
                Some(number) => format!("{}#{number}", notice.repository),
                None => notice.repository.to_string(),
            };
            let details = h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .when(unread, |d| {
                    d.child(
                        div()
                            .debug_selector(move || format!("unread-{at}"))
                            .flex_none()
                            .size(px(6.))
                            .rounded_full()
                            .bg(cx.theme().primary),
                    )
                })
                .child(
                    div()
                        .flex_none()
                        .max_w(relative(0.6))
                        .truncate()
                        .child(name),
                )
                .child((div().flex_1().min_w_0().truncate()).child(notice.reason.clone()))
                .child(
                    Button::new(("finish-notice", at))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Check)
                        .tooltip("Done: take it out of the inbox")
                        .debug_selector(move || format!("finish-notice-{at}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.finish_notice(at, cx)
                        })),
                );
            entry(
                ("notice", at),
                icon,
                color,
                notice.title.clone(),
                &notice.updated_at,
                details,
                false,
                false,
                cursor_at(at),
                cx,
            )
            .debug_selector(move || format!("notice-{at}"))
            .children(reveal(at))
            .on_click(cx.listener(move |this, _, window, cx| this.open_notice(at, window, cx)))
        });
        let count = inbox.notices.len();
        let status = match (count, inbox.loading, &inbox.error) {
            (0, false, None) => Some("No unread notifications".to_owned()),
            (0, ..) => None,
            (_, _, _) if inbox.more => Some(format!("The latest {count} unread")),
            _ => Some(format!("{count} unread")),
        };
        v_flex()
            .gap_2()
            .children((inbox.error.as_ref()).map(|error| {
                let host = (list.repository.as_ref()).map_or(github::GITHUB, |r| &r.host);
                let page = format!("https://{host}/notifications");
                crate::sign_in::error_line("inbox-sign-in", error, Some(page), cx)
            }))
            .children(status.map(|status| div().text_xs().text_color(muted).child(status)))
            .when(count == 0 && inbox.loading, |d| {
                d.child(crate::busy::placeholder("inbox-reading", 6))
            })
            .child(v_flex().gap_0p5().children(rows))
            .into_any_element()
    }
}

/// The icon of what `notice` is about, and its color.
fn notice_icon(notice: &Notice, cx: &App) -> (IconName, gpui::Hsla) {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let state = match notice.state.as_str() {
        "open" => Some(PullState::Open),
        "merged" => Some(PullState::Merged),
        "closed" => Some(PullState::Closed),
        _ => None,
    };
    match (notice.subject, state) {
        (Subject::Pull, Some(state)) => crate::chrome::pull_icon(state, notice.draft, cx),
        (Subject::Pull, None) => (IconName::GitPullRequest, muted),
        (Subject::Issue, Some(state)) => crate::chrome::issue_icon(state == PullState::Open, cx),
        (Subject::Issue, None) => (IconName::CircleDot, muted),
        (Subject::Commit, _) => (IconName::GitCommitHorizontal, muted),
        (Subject::Release, _) => (IconName::Tag, muted),
        (Subject::Runs, _) => (IconName::Play, muted),
        (Subject::Discussion, _) => (IconName::MessagesSquare, muted),
        (Subject::Alert, _) => (IconName::TriangleAlert, theme.warning),
        (Subject::Other, _) => (IconName::Bell, muted),
    }
}
