//! What happened to a pull request or an issue besides what is said on it (REVIEW-1): a line each,
//! led by an icon.

use detente_core::github::{self, Event, TimelineItem};
use gpui::assets::IconName;
use gpui::component::{ActiveTheme, Icon, Sizable, h_flex};
use gpui::{AnyElement, App, Div, Hsla, SharedString, div, prelude::*, px};

/// The icon of `event`, of a pull request or (not `pull`) an issue, when it is not a comment or a
/// review (those show who wrote them).
fn icon(event: &Event, pull: bool) -> IconName {
    match event {
        Event::Commit { .. } => IconName::GitCommitHorizontal,
        Event::ForcePushed { .. } => IconName::GitCompare,
        Event::ReviewRequested { .. } | Event::Assigned { .. } => IconName::UserPlus,
        Event::ReviewRequestRemoved { .. } | Event::Unassigned { .. } => IconName::UserMinus,
        Event::Labeled { .. } | Event::Unlabeled { .. } => IconName::Tag,
        Event::Closed { .. } if pull => IconName::GitPullRequestClosed,
        Event::Closed { reason, .. } => crate::chrome::closed_icon(reason.as_deref()),
        Event::Reopened if pull => IconName::GitPullRequest,
        Event::Reopened => IconName::CircleDot,
        Event::Duplicate { .. } => IconName::Copy,
        Event::Transferred { .. } => IconName::ArrowRightLeft,
        Event::Locked => IconName::Lock,
        Event::Unlocked => IconName::LockOpen,
        Event::Merged { .. } => IconName::GitMerge,
        Event::ReadyForReview => IconName::Eye,
        Event::ConvertedToDraft => IconName::GitPullRequestDraft,
        Event::Renamed { .. } => IconName::Pencil,
        Event::ReviewDismissed { .. } => IconName::X,
        Event::BaseChanged { .. } | Event::BranchDeleted { .. } | Event::BranchRestored => {
            IconName::GitBranch
        }
        Event::Stacked { .. } | Event::Unstacked { .. } => IconName::Layers,
        Event::AutoMergeEnabled | Event::AutoMergeDisabled { .. } => IconName::GitMerge,
        Event::Queued | Event::Dequeued { .. } => IconName::ListOrdered,
        Event::Milestoned { .. } | Event::Demilestoned { .. } => IconName::Milestone,
        Event::Mentioned { .. } => IconName::Link,
        Event::Review { .. } | Event::Comment { .. } => IconName::MessageSquare,
    }
}

/// The icon of `event`, as wide as an avatar.
pub(crate) fn lead(event: &Event, pull: bool, color: Hsla) -> AnyElement {
    div()
        .flex_none()
        .size(px(18.))
        .flex()
        .items_center()
        .justify_center()
        .child(Icon::new(icon(event, pull)).xsmall().text_color(color))
        .into_any_element()
}

/// What happened in `row`, one of [`github::rows`]: its labels in their colors, else in words.
pub(crate) fn said(row: &[TimelineItem], cx: &App) -> Div {
    let Some((added, names)) = github::row_labels(row) else {
        // Who said something is named in full, who did something by their login.
        let brief = !matches!(row[0].event, Event::Comment { .. } | Event::Review { .. });
        return div().child(crate::chrome::title(&github::row_summary(row, brief), cx));
    };
    let who = crate::chrome::login(row[0].actor.as_deref().unwrap_or("ghost"));
    let names = names.into_iter();
    h_flex()
        .flex_wrap()
        .gap_1()
        .child(format!("{who} {}", if added { "added" } else { "removed" }))
        .children(names.map(|(name, color)| crate::chrome::label(name.to_owned(), color, cx)))
}

/// When `row`, one of [`github::rows`], happened: as its last force-push or review, else as what it
/// starts with.
pub(crate) fn at(row: &[TimelineItem]) -> &str {
    let reviewed = matches!(row[0].event, Event::Review { .. });
    let pushed = github::row_pushed(row).is_some();
    let last = row.last().filter(|_| reviewed || pushed);
    &last.unwrap_or(&row[0]).at
}

/// `row`, one of [`github::rows`] of an issue's events: what happened and when. One about another
/// issue, a pull request, or a commit opens it.
pub(crate) fn line(row: &[TimelineItem], cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (muted, hover) = (theme.muted_foreground, theme.list_hover);
    let item = &row[0];
    let id = SharedString::from(format!("happened-{}", item.at));
    let selector = id.clone();
    h_flex()
        .id(id)
        .debug_selector(move || selector.to_string())
        .items_start()
        .gap_2()
        // Its icon is under the avatars of what is said.
        .px(px(9.))
        .rounded_md()
        .text_sm()
        .text_color(muted)
        .when_some(item.leads_to().map(str::to_owned), |d, link| {
            d.cursor_pointer()
                .hover(|d| d.bg(hover))
                .on_click(move |_, window, cx| {
                    let link = link.clone();
                    window.dispatch_action(Box::new(crate::links::FollowLink { link }), cx)
                })
        })
        .child(lead(&item.event, false, muted))
        .child(said(row, cx).flex_1().min_w_0())
        .child(
            div()
                .flex_none()
                .pt(px(2.))
                .text_xs()
                .child(crate::chrome::ago(at(row))),
        )
        .into_any_element()
}
