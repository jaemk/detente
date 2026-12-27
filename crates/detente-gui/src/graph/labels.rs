//! What points at a commit, before its subject in the commit graph (GITOPS-8).

use detente_core::graph::Label;
use gpui::assets::IconName;
use gpui::component::tooltip::Tooltip;
use gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui::{AnyElement, App, SharedString, div, prelude::*, px};

/// The most labels a row shows before it counts the rest, and in a narrow view.
const MOST: usize = 3;
const MOST_NARROW: usize = 1;

/// The remote and the branch's name there, of a remote's branch.
fn on_remote(label: &Label) -> Option<(&str, &str)> {
    match label {
        Label::Remote(full) => full.split_once('/'),
        _ => None,
    }
}

/// `labels` as a row shows them: a branch and those of its name on remotes are one, with the names
/// of the remotes.
fn joined(labels: &[Label]) -> Vec<(&Label, Vec<&str>)> {
    let remotes_of = |label: &Label| match label {
        Label::Branch(branch, _) => (labels.iter().filter_map(on_remote))
            .filter(|(_, name)| name == branch)
            .map(|(remote, _)| remote)
            .collect(),
        _ => Vec::new(),
    };
    let is_local = |name: &str| {
        let mut all = labels.iter();
        all.any(|label| matches!(label, Label::Branch(branch, _) if branch == name))
    };
    (labels.iter())
        .filter(|label| !on_remote(label).is_some_and(|(_, name)| is_local(name)))
        .map(|label| (label, remotes_of(label)))
        .collect()
}

/// What a label is, in words.
fn said(label: &Label, remotes: &[&str]) -> String {
    match label {
        Label::Head => "Checked out, on no branch".into(),
        Label::Branch(name, on) => {
            let on = if *on { ", checked out" } else { "" };
            let remotes = match remotes.is_empty() {
                true => String::new(),
                false => format!(", the same on {}", remotes.join(" and ")),
            };
            format!("Branch {name}{on}{remotes}")
        }
        Label::Remote(name) => format!("Branch {name}"),
        Label::Tag(name) => format!("Tag {name}"),
    }
}

/// The labels of the commit in row `at`, those past the most as a count, all named on hover.
pub(super) fn drawn(at: usize, labels: &[Label], narrow: bool, cx: &App) -> Vec<AnyElement> {
    let theme = cx.theme();
    let (most, width) = match narrow {
        true => (MOST_NARROW, px(130.)),
        false => (MOST, px(260.)),
    };
    let labels = joined(labels);
    let chip = |n: usize, tip: String| {
        let id = SharedString::from(format!("label-{at}-{n}"));
        h_flex()
            .id(id.clone())
            .debug_selector(move || id.to_string())
            .flex_none()
            .gap_0p5()
            .px_1()
            .rounded_sm()
            .text_xs()
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
    };
    let mut drawn: Vec<AnyElement> = (labels.iter().enumerate().take(most))
        .map(|(n, (label, remotes))| {
            let (icon, name, color, bold) = match label {
                Label::Head => (IconName::GitCommitHorizontal, "HEAD", theme.warning, true),
                Label::Branch(name, on) => (IconName::GitBranch, name.as_str(), theme.green, *on),
                Label::Remote(name) => (IconName::Cloud, name.as_str(), theme.blue, false),
                Label::Tag(name) => (IconName::Tag, name.as_str(), theme.yellow, false),
            };
            chip(n, said(label, remotes))
                .max_w(width)
                .bg(crate::chrome::tint(color, if bold { 0.3 } else { 0.12 }))
                .when(bold, |d| d.font_weight(gpui::FontWeight::BOLD))
                .child(Icon::new(icon).xsmall().text_color(color))
                .child(div().min_w_0().truncate().child(name.to_owned()))
                .when(!remotes.is_empty(), |d| {
                    d.child(Icon::new(IconName::Cloud).xsmall().text_color(theme.blue))
                })
                .into_any_element()
        })
        .collect();
    let rest: Vec<String> = (labels.iter().skip(most))
        .map(|(label, remotes)| said(label, remotes))
        .collect();
    if !rest.is_empty() {
        let more = chip(most, rest.join("\n"))
            .bg(theme.muted)
            .text_color(theme.muted_foreground)
            .child(format!("+{}", rest.len()));
        drawn.push(more.into_any_element());
    }
    drawn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_and_its_remotes_are_one_label() {
        let remote = |name: &str| Label::Remote(name.into());
        let main = Label::Branch("main".into(), true);
        let slashed = Label::Branch("fix/a".into(), false);
        let tag = Label::Tag("main".into());
        let labels = [
            main.clone(),
            remote("origin/main"),
            remote("fork/main"),
            tag.clone(),
            remote("origin/other"),
            slashed.clone(),
            remote("origin/fix/a"),
        ];
        let shown = joined(&labels);
        assert_eq!(
            shown,
            [
                (&main, vec!["origin", "fork"]),
                (&tag, vec![]),
                (&remote("origin/other"), vec![]),
                (&slashed, vec!["origin"]),
            ]
        );
        let said: Vec<String> = (shown.iter()).map(|(l, r)| said(l, r)).collect();
        assert_eq!(
            said,
            [
                "Branch main, checked out, the same on origin and fork",
                "Tag main",
                "Branch origin/other",
                "Branch fix/a, the same on origin",
            ]
        );
    }
}
