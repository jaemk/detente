//! The Inbox of the For You tab (REVIEW-1): the viewer's unread notifications on GitHub, of every
//! repository.

use std::collections::HashSet;
use std::ops::Range;

use detente_core::github::{Notice, Subject};

use super::*;

/// The viewer's unread notifications.
#[derive(Default)]
pub struct Inbox {
    /// Whether the For You tab shows it, not pull requests.
    pub shown: bool,
    /// Those of a repository together, the one with the latest first.
    pub notices: Vec<Notice>,
    /// Whether GitHub has more than those.
    pub more: bool,
    pub loading: bool,
    /// Why they could not be read, or one not taken out.
    pub error: Option<String>,
    /// The ids of those opened from it: read, and listed until it is read again.
    opened: HashSet<String>,
    /// The ids of those taken out, with when they were updated: a read that GitHub answers with
    /// one still does not list it again until something new happens there.
    finished: HashSet<(String, String)>,
    id: u64,
}

impl Inbox {
    /// What the button showing it says: with how many are unread.
    pub(super) fn label(&self) -> String {
        let unread = (self.notices.iter()).filter(|n| !self.opened.contains(&n.id));
        match (unread.count(), self.more) {
            (0, _) => "Inbox".into(),
            (count, true) => format!("Inbox {count}+"),
            (count, false) => format!("Inbox {count}"),
        }
    }

    /// Where the notifications of each repository are.
    fn groups(&self) -> Vec<Range<usize>> {
        let mut at = 0;
        (self.notices)
            .chunk_by(|a, b| a.repository.same(&b.repository))
            .map(|group| {
                at += group.len();
                at - group.len()..at
            })
            .collect()
    }
}

/// `notices` with those of a repository together, where its first was.
fn by_repository(notices: Vec<Notice>) -> Vec<Notice> {
    let mut groups: Vec<Vec<Notice>> = Vec::new();
    for notice in notices {
        match (groups.iter_mut()).find(|g| g[0].repository.same(&notice.repository)) {
            Some(group) => group.push(notice),
            None => groups.push(vec![notice]),
        }
    }
    groups.concat()
}

fn key(notice: &Notice) -> (String, String) {
    (notice.id.clone(), notice.updated_at.clone())
}

impl Workspace {
    /// Shows the inbox in the For You tab, in place of a search, and gives it the keys.
    pub fn show_inbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut().filter(|list| !list.inbox.shown) else {
            return;
        };
        list.inbox.shown = true;
        list.cursor = Some(0);
        let focus = list.focus.clone();
        if !list.for_you.search.is_empty() {
            list.for_you.start(list.for_you.concern);
            self.type_search("", window, cx);
        }
        window.focus(&focus, cx);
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
                let in_front = list.inbox.shown && list.tab == ListTab::ForYou;
                list.inbox.loading = false;
                match read {
                    Ok((mut notices, more)) => {
                        notices.retain(|n| !list.inbox.finished.contains(&key(n)));
                        let notices = by_repository(notices);
                        let at = (list.cursor.filter(|_| in_front))
                            .and_then(|at| Some((at, list.inbox.notices.get(at)?.id.clone())));
                        let some = !notices.is_empty();
                        if let Some((at, id)) = at {
                            // The keys stay at the notification they were at.
                            list.cursor = (notices.iter().position(|n| n.id == id))
                                .or(some.then(|| at.min(notices.len() - 1)));
                        } else if in_front {
                            list.cursor = list.cursor.filter(|_| some).map(|_| 0);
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
    /// browser, and marks it read. The keys are at it until what is opened takes them.
    pub fn open_notice(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        let Some(notice) = list.inbox.notices.get(at).cloned() else {
            return;
        };
        list.cursor = Some(at);
        window.focus(&list.focus, cx);
        match detente_core::links::shown_here(&notice.url) {
            // One in no folder here is offered to be cloned, as in the lists.
            true => self.follow_link(&notice.url, window, cx),
            false => cx.open_url(&notice.url),
        }
        if let Some(list) = self.pull_list.as_mut()
            && list.inbox.opened.insert(notice.id.clone())
        {
            let connect = cx.default_global::<GitHub>().clone();
            let (id, host) = (notice.id.clone(), notice.repository.host);
            let read = cx.background_spawn(async move { connect.0(&host)?.read_notice(&id) });
            cx.spawn(async move |this, cx| {
                if read.await.is_ok() {
                    return;
                }
                let _ = this.update(cx, |this, cx| {
                    if let Some(list) = this.pull_list.as_mut() {
                        list.inbox.opened.remove(&notice.id);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// Takes the notification at `at` out of the inbox. It is back when GitHub does not.
    pub fn finish_notice(&mut self, at: usize, cx: &mut Context<Self>) {
        self.finish_notices(at..at + 1, cx);
    }

    /// Takes the notification the keys are at out of the inbox.
    pub fn finish_notice_at_keys(&mut self, cx: &mut Context<Self>) {
        let list = self.pull_list.as_ref().filter(|list| list.inbox.shown);
        if let Some(at) = list.and_then(|list| list.cursor) {
            self.finish_notice(at, cx);
        }
    }

    /// Takes the notifications at `at` out of the inbox, one after the other. Once GitHub does
    /// not take one, it and those after it are back.
    fn finish_notices(&mut self, at: Range<usize>, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        let Some(first) = list.inbox.notices.get(at.clone()).and_then(<[_]>::first) else {
            return;
        };
        let host = first.repository.host.clone();
        let mut taken: Vec<Notice> = list.inbox.notices.drain(at.clone()).collect();
        let had_keys = list.cursor.is_some_and(|c| at.contains(&c));
        let left = list.inbox.notices.len();
        list.cursor = list.cursor.filter(|_| left > 0).map(|c| match c {
            _ if c >= at.end => c - taken.len(),
            _ => c.min(at.start).min(left - 1),
        });
        let went_to = list.cursor;
        list.inbox.finished.extend(taken.iter().map(key));
        let connect = cx.default_global::<GitHub>().clone();
        let done = cx.background_spawn(async move {
            let mut finished = 0;
            let result = connect.0(&host).and_then(|mut client| {
                taken.iter().try_for_each(|notice| {
                    client.finish_notice(&notice.id)?;
                    finished += 1;
                    Ok(())
                })
            });
            result.map_err(|error| (taken.split_off(finished), error))
        });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |this, cx| {
                let Some(list) = this.pull_list.as_mut() else {
                    return;
                };
                let inbox = &mut list.inbox;
                let Err((kept, error)) = done else {
                    // It takes them again.
                    if inbox.error.take().is_some() {
                        cx.notify();
                    }
                    // There are more than were read.
                    if inbox.notices.is_empty() && inbox.more {
                        this.read_inbox(false, cx);
                    }
                    return;
                };
                // The keys are at the one they were at, back or not.
                let at_keys = match had_keys && list.cursor == went_to {
                    true => kept.first(),
                    false => list.cursor.and_then(|c| inbox.notices.get(c)),
                };
                let at_keys = at_keys.map(|notice| notice.id.clone());
                for notice in &kept {
                    inbox.finished.remove(&key(notice));
                }
                let start = at.start.min(inbox.notices.len());
                inbox.notices.splice(start..start, kept);
                inbox.notices = by_repository(std::mem::take(&mut inbox.notices));
                if let Some(id) = at_keys {
                    list.cursor = inbox.notices.iter().position(|n| n.id == id);
                }
                inbox.error = Some(error);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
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
        let row = |at: usize| {
            let notice = &inbox.notices[at];
            let (icon, color) = notice_icon(notice, cx);
            let unread = !inbox.opened.contains(&notice.id);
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
                .children(
                    notice
                        .number
                        .map(|n| div().flex_none().child(format!("#{n}"))),
                )
                .child((div().flex_1().min_w_0().truncate()).child(notice.reason.clone()))
                .child(
                    Button::new(("finish-notice", at))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Check)
                        .tooltip("Done: take it out of the inbox (e)")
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
        };
        let groups = inbox.groups().into_iter().map(|group| {
            let (at, count) = (group.start, group.len());
            let heading = h_flex()
                .gap_2()
                .px_2()
                .text_xs()
                .text_color(muted)
                .child((div().min_w_0().truncate()).child(inbox.notices[at].repository.to_string()))
                .child(
                    div()
                        .flex_1()
                        .text_color(muted.opacity(0.7))
                        .child(count.to_string()),
                )
                .when(count > 1, |d| {
                    let group = group.clone();
                    d.child(
                        Button::new(("finish-group", at))
                            .ghost()
                            .xsmall()
                            .icon(IconName::CheckCheck)
                            .tooltip(format!("Done: take these {count} out of the inbox"))
                            .debug_selector(move || format!("finish-group-{at}"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.finish_notices(group.clone(), cx)
                            })),
                    )
                });
            v_flex().gap_0p5().child(heading).children(group.map(&row))
        });
        let count = inbox.notices.len();
        let status = match (count, inbox.loading, &inbox.error) {
            (0, false, None) => Some("No unread notifications".to_owned()),
            (0, ..) => None,
            _ if inbox.more => Some(format!("The latest {count}")),
            _ => None,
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
            .children(groups)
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
        (Subject::Issue, Some(state)) => {
            let reason = notice.state_reason.as_deref();
            crate::chrome::issue_icon(state == PullState::Open, reason, cx)
        }
        (Subject::Issue, None) => (IconName::CircleDot, muted),
        (Subject::Commit, _) => (IconName::GitCommitHorizontal, muted),
        (Subject::Release, _) => (IconName::Tag, muted),
        (Subject::Runs, _) => (IconName::Play, muted),
        (Subject::Discussion, _) => (IconName::MessagesSquare, muted),
        (Subject::Alert, _) => (IconName::TriangleAlert, theme.warning),
        (Subject::Other, _) => (IconName::Bell, muted),
    }
}
