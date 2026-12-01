#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]
#![doc = include_str!("../README.md")]

use gpui::{
    App, Bounds, Context, KeyBinding, QuitMode, TitlebarOptions, Window, WindowBounds,
    WindowOptions, actions, div, prelude::*, px, size,
};

actions!(
    detente,
    [
        /// Quit the application.
        Quit,
    ]
);

/// The main window's root view.
pub struct Home;

impl Render for Home {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .size_full()
            .items_center()
            .justify_center()
            .child("detente")
    }
}

/// Initializes GPUI Kit and registers key bindings and app-wide actions.
pub fn init(cx: &mut App) {
    gpui::init(cx);
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("ctrl-q", Quit, None),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
}

/// Runs the app with one main window until it is closed.
pub fn run() {
    let app = gpui::application()
        .with_assets(gpui::assets::Assets)
        .with_quit_mode(QuitMode::LastWindowClosed);
    app.run(|cx| {
        init(cx);
        let size = size(px(1200.0), px(760.0));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size, cx))),
            titlebar: Some(TitlebarOptions {
                title: Some("detente".into()),
                ..Default::default()
            }),
            app_id: Some("detente".into()),
            ..Default::default()
        };
        if let Err(error) = gpui::open_window(options, cx, |_, cx| cx.new(|_| Home)) {
            log::error!("could not open a window: {error:#}");
            cx.quit();
        }
        cx.activate(true);
    });
}
