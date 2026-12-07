//! The app's menus and the windows they open (WORKSP-1).

use detente_gui::instance::Instance;
use gpui::{MenuItem, TestAppContext};

#[gpui::test]
fn the_menus_open_windows(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let menus = detente_gui::menus();
    let names: Vec<_> = menus.iter().map(|m| m.name.to_string()).collect();
    assert_eq!(names, ["detente", "Window", "Go"]);
    let Some(MenuItem::Action { name, action, .. }) = menus[1].items.first() else {
        panic!("the Window menu starts with an action");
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
