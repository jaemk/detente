//! The welcome page of an empty pane (WORKSP-14): what to open, and what to do in the repository
//! shown.

use std::path::{Path, PathBuf};

use detente_core::git::Repo;
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, Icon, Sizable, StyledExt, h_flex, v_flex};
use gpui::{Action, App, Div, Window, div, prelude::*, px};

use crate::chrome::PathText;

/// The page, over `repo` when one is shown: buttons to open a folder or a file, what to do in
/// `repo`, the pull requests to review, the other repositories shown lately (the next steps before
/// there are any), then the settings and the documentation, each with its key from the keymap, so a
/// remapped key shows as remapped.
pub(crate) fn page(repo: Option<Repo>, window: &Window, cx: &App) -> Div {
    let theme = cx.theme();
    let (fg, muted, hover, border) = (
        theme.foreground,
        theme.muted_foreground,
        theme.list_hover,
        theme.border,
    );
    let open =
        |button: Button, action: Box<dyn Action>| {
            let keys = crate::key_text(action.as_ref(), "Workspace", window, cx);
            v_flex()
                .flex_1()
                .gap_1()
                .child(button.w_full().on_click(move |_, window, cx| {
                    window.dispatch_action(action.boxed_clone(), cx)
                }))
                .child(
                    div()
                        .text_center()
                        .text_xs()
                        .child(keys.unwrap_or_default()),
                )
        };
    let buttons = h_flex()
        .w_full()
        .items_start()
        .gap_3()
        .child(open(
            Button::new("welcome-folder")
                .map(|b| match repo {
                    Some(_) => b.outline(),
                    None => b.primary(),
                })
                .icon(IconName::FolderOpen)
                .label("Open Folder..."),
            Box::new(crate::OpenFolder),
        ))
        .child(open(
            Button::new("welcome-file")
                .outline()
                .icon(IconName::File)
                .label("Open File..."),
            Box::new(crate::OpenFile),
        ));
    let row = |id: (&'static str, usize), icon: IconName| {
        h_flex()
            .id(id)
            .debug_selector(move || format!("{}-{}", id.0, id.1))
            .w_full()
            .px_2()
            .py_1()
            .gap_2()
            .rounded_md()
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .child(Icon::from(icon).small().text_color(muted))
    };
    let name = |folder: &Path| {
        folder.file_name().map_or_else(
            || folder.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    };
    let shown = repo.as_ref().map(Repo::root);
    let recent: Vec<PathBuf> = (cx.try_global::<crate::start::RecentFolders>())
        .map(|r| {
            let others = r.folders.iter().filter(|f| Some(f.as_path()) != shown);
            others.take(crate::start::RECENT_SHOWN).cloned().collect()
        })
        .unwrap_or_default();
    // Each by its name and where it is.
    let recent: Vec<_> = (recent.into_iter().enumerate())
        .map(|(i, folder)| {
            let name = name(&folder);
            let place = folder
                .parent()
                .map(crate::start::home_relative)
                .unwrap_or_default();
            row(("recent", i), IconName::Folder)
                .child(div().flex_none().text_color(fg).child(name))
                .child(div().truncate_path().text_xs().child(place))
                .on_click(move |_, window, cx| {
                    let open = crate::OpenPath {
                        path: folder.clone(),
                    };
                    window.dispatch_action(Box::new(open), cx)
                })
        })
        .collect();
    let actions = |id: &'static str, actions: Vec<(&'static str, IconName, Box<dyn Action>)>| {
        let rows = actions.into_iter().enumerate();
        rows.map(|(i, (name, icon, action))| {
            let keys = crate::key_text(action.as_ref(), "Workspace", window, cx);
            row((id, i), icon)
                .child(div().flex_1().text_color(fg).child(name))
                .children(keys.map(|keys| div().text_xs().child(keys)))
                .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
        })
        .collect::<Vec<_>>()
    };
    let section = |heading: String| {
        let heading = div().px_2().pb_1().text_xs().font_semibold().child(heading);
        v_flex().w_full().child(heading)
    };
    let here = shown.map(|root| {
        let rows: Vec<(&str, IconName, Box<dyn Action>)> = vec![
            (
                "Find Files and Text",
                IconName::Search,
                Box::new(crate::FindEverywhere),
            ),
            (
                "Uncommitted Changes",
                IconName::GitCompare,
                Box::new(crate::ShowChanges),
            ),
            (
                "Pull Requests",
                IconName::GitPullRequest,
                Box::new(crate::ListPulls),
            ),
            (
                "Commit Graph",
                IconName::GitGraph,
                Box::new(crate::ShowGraph),
            ),
        ];
        section(name(root)).children(actions("here", rows))
    });
    let more: Vec<(&str, IconName, Box<dyn Action>)> = vec![
        (
            "Open Pull Request, Issue, or Link...",
            IconName::Link,
            Box::new(crate::OpenLink),
        ),
        (
            "Settings",
            IconName::Settings,
            Box::new(crate::ShowSettings),
        ),
        (
            "Documentation",
            IconName::BookOpen,
            Box::new(crate::OpenDocs),
        ),
    ];
    let more = actions("welcome", more);
    v_flex()
        .debug_selector(|| "welcome".into())
        .w(px(520.))
        .max_w_full()
        .gap_5()
        .child(
            v_flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .text_2xl()
                        .font_semibold()
                        .text_color(fg)
                        .child("detente"),
                )
                .child("Review code, pull requests, and merge conflicts"),
        )
        .child(buttons)
        .children(here)
        .children(crate::first_run::steps(cx))
        .children(crate::requests::section(cx))
        .when(!recent.is_empty(), |d| {
            d.child(section("Recent repositories".into()).children(recent))
        })
        .child(
            v_flex()
                .w_full()
                .pt_3()
                .border_t_1()
                .border_color(border)
                .children(more),
        )
}
