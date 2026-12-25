//! The app's menus and the windows they open (WORKSP-1).

use detente_core::command::{Command, Request, Target};
use detente_gui::instance::Instance;
use detente_gui::menu_bar::{Marks, SHOWN};
use detente_gui::workspace::Workspace;
use gpui::{Entity, MenuItem, Modifiers, TestAppContext, VisualTestContext};

#[gpui::test]
fn the_menus_open_windows(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let menus = cx.update(|cx| detente_gui::menus(cx));
    let names: Vec<_> = menus.iter().map(|m| m.name.to_string()).collect();
    assert_eq!(
        names,
        [
            "detente",
            "File",
            "Edit",
            "View",
            "Go",
            "Review",
            "Pull Request",
            "Agent",
            "Git",
            "Conflicts",
            "Window",
            "Help"
        ]
    );
    let Some(MenuItem::Action { name, action, .. }) = menus[1].items.first() else {
        panic!("the File menu starts with an action");
    };
    assert_eq!(name.as_ref(), "New Window");

    let windows = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            cx.try_global::<Instance>()
                .map(|i| i.windows.iter().map(|w| w.workspace.read(cx).id).collect())
                .unwrap_or_else(Vec::new)
        })
    };
    assert_eq!(windows(cx), Vec::<u64>::new());
    cx.update(|cx| cx.dispatch_action(action.as_ref()));
    cx.run_until_parked();
    cx.update(|cx| cx.dispatch_action(&detente_gui::NewWindow));
    cx.run_until_parked();
    assert_eq!(windows(cx), [1, 2], "each is its own workspace window");
}

#[gpui::test]
fn each_action_is_in_one_menu(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let mut seen = std::collections::HashSet::new();
    let mut menus = cx.update(|cx| detente_gui::menus(cx));
    while let Some(menu) = menus.pop() {
        for item in menu.items {
            match item {
                MenuItem::Action { name, action, .. } => {
                    assert!(seen.insert(action.name()), "{name} is in two menus");
                }
                MenuItem::Submenu(menu) => menus.push(menu),
                MenuItem::Separator | MenuItem::SystemMenu(_) => {}
            }
        }
    }
    assert!(seen.contains("detente::ChooseTheme"), "one of a submenu");
}

#[gpui::test]
fn help_opens_the_docs_and_the_issues(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    cx.update(|cx| cx.dispatch_action(&detente_gui::OpenDocs));
    assert_eq!(cx.opened_url().as_deref(), Some(detente_gui::DOCS_URL));
    cx.update(|cx| cx.dispatch_action(&detente_gui::ReportIssue));
    assert_eq!(cx.opened_url().as_deref(), Some(detente_gui::ISSUES_URL));
}

#[gpui::test]
fn open_recent_lists_the_recent_folders(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let file = |cx: &mut TestAppContext| {
        cx.update(|cx| detente_gui::menus(cx))
            .into_iter()
            .find(|m| m.name.as_ref() == "File")
            .unwrap()
    };
    let recent = |menu: &gpui::Menu| {
        menu.items.iter().find_map(|item| match item {
            MenuItem::Submenu(sub) if sub.name.as_ref() == "Open Recent" => Some(sub.items.len()),
            _ => None,
        })
    };
    assert_eq!(recent(&file(cx)), None, "none without recent folders");
    let folders: Vec<std::path::PathBuf> = (0..12).map(|i| format!("/r/{i}").into()).collect();
    cx.update(|cx| {
        cx.set_global(detente_gui::start::RecentFolders {
            file: None,
            folders,
        })
    });
    let menu = file(cx);
    assert_eq!(recent(&menu), Some(detente_gui::RECENT_IN_MENU));
    let Some(MenuItem::Submenu(sub)) = menu.items.get(3) else {
        panic!("after Open Folder...");
    };
    let Some(MenuItem::Action { name, action, .. }) = sub.items.first() else {
        panic!("an action");
    };
    assert_eq!(name.as_ref(), "/r/0");
    assert_eq!(action.name(), "detente::OpenPath");
}

/// A window on `a.md` of a repository, drawn.
fn window(
    cx: &mut TestAppContext,
    d: &std::path::Path,
) -> (Entity<Workspace>, gpui::AnyWindowHandle) {
    let ok = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(d)
        .status();
    assert!(ok.unwrap().success());
    std::fs::write(d.join("a.md"), "# One\n").unwrap();
    let request = Request {
        id: 1,
        target: Target::Focused,
        session: None,
        named: false,
        command: Command::Open {
            repo: d.to_path_buf(),
            path: "a.md".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    };
    let opening = cx
        .update(|cx| cx.spawn(async move |cx| detente_gui::instance::run(None, request, cx).await));
    cx.foreground_executor().block_test(opening).unwrap();
    cx.run_until_parked();
    let window = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    (window.workspace, window.handle)
}

#[gpui::test]
fn the_menu_bar_opens_one_menu_after_another(cx: &mut TestAppContext) {
    if !SHOWN {
        return;
    }
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let (ws, handle) = window(cx, dir.path());
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    let opened = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let bar = ws.read(cx).menu_bar.as_ref()?.read(cx);
            bar.opened().map(|name| name.to_string())
        })
    };
    let at = |vcx: &mut VisualTestContext, selector: &'static str| {
        let bounds = vcx.debug_bounds(selector);
        bounds.unwrap_or_else(|| panic!("{selector}")).center()
    };
    // A review window leaves out Conflicts.
    assert!(vcx.debug_bounds("menu-Conflicts").is_none());

    // The mouse opens a menu, and with one open the one it is over; so do the keys, wrapping.
    let window = at(vcx, "menu-Window");
    vcx.simulate_click(window, Modifiers::none());
    assert_eq!(opened(vcx).as_deref(), Some("Window"));
    // Both keys of a chord are shown.
    assert!(
        vcx.debug_bounds("keys-Next Pane-ctrl-k ctrl-right")
            .is_some()
    );
    let help = at(vcx, "menu-Help");
    vcx.simulate_mouse_move(help, None, Modifiers::none());
    assert_eq!(opened(vcx).as_deref(), Some("Help"));
    vcx.simulate_keystrokes("right");
    assert_eq!(opened(vcx).as_deref(), Some("detente"));
    vcx.simulate_keystrokes("left left");
    assert_eq!(opened(vcx).as_deref(), Some("Window"));
    vcx.simulate_keystrokes("escape");
    assert_eq!(opened(vcx), None);
    // Closed, the mouse over one opens nothing; a second click closes the one it opened.
    vcx.simulate_mouse_move(window, None, Modifiers::none());
    assert_eq!(opened(vcx), None);
    vcx.simulate_click(help, Modifiers::none());
    assert_eq!(opened(vcx).as_deref(), Some("Help"));
    vcx.simulate_click(help, Modifiers::none());
    assert_eq!(opened(vcx), None);
}

#[gpui::test]
fn an_item_runs_in_the_shown_view_from_the_file_tree(cx: &mut TestAppContext) {
    if !SHOWN {
        return;
    }
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let (ws, handle) = window(cx, dir.path());
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.dispatch_action(detente_gui::FocusFileTree);
    vcx.run_until_parked();
    let marks = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| cx.try_global::<Marks>().cloned().unwrap_or_default().0)
    };
    let choose = |vcx: &mut VisualTestContext, menu: &'static str, item: &'static str| {
        for selector in [menu, item] {
            let bounds = vcx.debug_bounds(selector);
            let at = bounds.unwrap_or_else(|| panic!("{selector}")).center();
            vcx.simulate_click(at, Modifiers::none());
            vcx.run_until_parked();
        }
    };
    let wrapped = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let code = ws.read(cx).panes()[0].tabs[0].view.code().unwrap();
            code.read(cx).wrapped
        })
    };
    assert!(wrapped(vcx));
    choose(vcx, "menu-View", "item-Wrap Lines");
    assert!(!wrapped(vcx), "the tree wraps nothing itself");

    // What is on has a mark once its menu opens again.
    let on = marks(vcx);
    assert!(on.contains(&"detente::ToggleWrap"), "before: {on:?}");
    choose(vcx, "menu-View", "item-Preview Markdown");
    assert!(!marks(vcx).contains(&"detente::ToggleWrap"));
    choose(vcx, "menu-View", "item-File Tree");
    let on = marks(vcx);
    assert!(on.contains(&"detente::TogglePreview"), "{on:?}");
    assert!(on.contains(&"detente::ToggleFileTree"), "{on:?}");
    let hidden = vcx.update(|_, cx| ws.read(cx).tree.hidden);
    assert!(hidden);
}

#[gpui::test]
fn the_palette_names_commands_as_the_menus_do(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let (ws, handle) = window(cx, dir.path());
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    // The first of what is listed for `query`, with the menu it is in.
    let first = |vcx: &mut VisualTestContext, query: &str| {
        vcx.simulate_keystrokes("secondary-shift-p");
        vcx.simulate_input(query);
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let palette = ws.read(cx).palette.as_ref().expect("open");
            let entry = &palette.entries[palette.shown[0]];
            let menu = entry.menu.as_ref().map(|menu| menu.to_string());
            (entry.title.clone(), menu.unwrap_or_default())
        })
    };
    let close = |vcx: &mut VisualTestContext| {
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
    };
    let named = |title: &str, menu: &str| (title.to_owned(), menu.to_owned());
    // Found by the menu's words, by the action's own name, and with the menu's.
    for query in ["find in file", "edit search"] {
        assert_eq!(first(vcx, query), named("Find in File", "Edit"), "{query}");
        close(vcx);
    }
    assert_eq!(first(vcx, "list runs"), named("Action Runs", "Review"));
    close(vcx);
    assert_eq!(first(vcx, "code font"), named("Code Font", "View"));
    close(vcx);

    // From the file tree, what only the shown view does is listed too, and runs there.
    vcx.dispatch_action(detente_gui::FocusFileTree);
    vcx.run_until_parked();
    assert_eq!(first(vcx, "wrap"), named("Wrap Lines", "View"));
    assert!(vcx.debug_bounds("palette-doc").is_some());
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let (wrapped, focused) = vcx.update(|window, cx| {
        let view = &ws.read(cx).panes()[0].tabs[0].view;
        let focused = view.focus_handle(cx).is_focused(window);
        (view.code().unwrap().read(cx).wrapped, focused)
    });
    assert_eq!((wrapped, focused), (false, true));
}
