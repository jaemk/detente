//! The size and place of windows, whether they were maximized, and the widths of a workspace's
//! panels and which were hidden, kept between runs (WORKSP-1): a new window opens as the window
//! that changed last was.

use std::path::PathBuf;
use std::time::Duration;

use detente_core::recent::{self, Folded, Layout, Section};
use gpui::{App, Bounds, Global, Pixels, Size, Window, WindowBounds, point, px, size};

/// How long after a change the layout is written, so a drag writes it once.
const WRITE_AFTER: Duration = Duration::from_millis(500);
/// The smallest size kept; a smaller one opens at the default.
const SMALLEST: (f32, f32) = (400., 300.);
/// How far each window open moves a new one down and right, so it does not cover the others.
const CASCADE: f32 = 28.;

/// The layout file and what it holds.
struct Saved {
    path: PathBuf,
    layout: Option<Layout>,
    /// Whether a write is waiting.
    writing: bool,
}

impl Global for Saved {}

/// Keeps the layout in the user's file (`recent::layout_path`).
pub fn init(cx: &mut App) {
    if let Some(path) = recent::layout_path() {
        init_at(path, cx);
    }
}

/// Keeps the layout in the file at `path`, reading what it holds.
pub fn init_at(path: PathBuf, cx: &mut App) {
    let layout = recent::load_layout(&path);
    cx.set_global(Folds(layout.map(|l| l.folded).unwrap_or_default()));
    cx.set_global(Saved {
        path,
        layout,
        writing: false,
    });
}

/// Where a new window opens: where the window that changed last was, moved down and right for
/// each window open, with its size; else `default` centered. A place off every display is
/// centered instead, and one that was maximized opens maximized.
pub fn window_bounds(default: Size<Pixels>, cx: &App) -> WindowBounds {
    let saved = (cx.try_global::<Saved>())
        .and_then(|s| s.layout)
        .filter(|l| l.width >= SMALLEST.0 && l.height >= SMALLEST.1);
    let Some(layout) = saved else {
        return WindowBounds::Windowed(Bounds::centered(None, default, cx));
    };
    let step = CASCADE * cx.windows().len() as f32;
    let origin = point(px(layout.x + step), px(layout.y + step));
    let size = size(px(layout.width), px(layout.height));
    let on_a_display = cx.displays().iter().any(|d| d.bounds().contains(&origin));
    let bounds = match on_a_display {
        true => Bounds { origin, size },
        false => Bounds::centered(None, size, cx),
    };
    match layout.maximized {
        true => WindowBounds::Maximized(bounds),
        false => WindowBounds::Windowed(bounds),
    }
}

/// Whether the file tree, and the side panel, were hidden.
pub fn hidden(cx: &App) -> (bool, bool) {
    let layout = cx.try_global::<Saved>().and_then(|s| s.layout);
    layout.map_or((false, false), |l| (l.tree_hidden, l.side_hidden))
}

/// The side panel's and the file tree's widths, when they were dragged.
pub fn widths(cx: &App) -> (Option<f32>, Option<f32>) {
    let layout = cx.try_global::<Saved>().and_then(|s| s.layout);
    (
        layout.and_then(|l| l.side_width),
        layout.and_then(|l| l.tree_width),
    )
}

/// The conflict view's file list's width, when it was dragged.
pub fn conflicts_width(cx: &App) -> Option<f32> {
    (cx.try_global::<Saved>())
        .and_then(|s| s.layout)
        .and_then(|l| l.conflicts_width)
}

/// Keeps the conflict view's file list's width, and `window`'s size and place.
pub fn conflicts_width_changed(width: f32, window: &Window, cx: &mut App) {
    update(window, cx, |layout| layout.conflicts_width = Some(width));
}

/// Keeps `window`'s size and place.
pub fn bounds_changed(window: &Window, cx: &mut App) {
    update(window, cx, |_| {});
}

/// Keeps the side panel's width, and `window`'s size and place.
pub fn side_width_changed(width: f32, window: &Window, cx: &mut App) {
    update(window, cx, |layout| layout.side_width = Some(width));
}

/// Keeps the file tree's width, and `window`'s size and place.
pub fn tree_width_changed(width: f32, window: &Window, cx: &mut App) {
    update(window, cx, |layout| layout.tree_width = Some(width));
}

/// Keeps whether the file tree is hidden, and `window`'s size and place.
pub fn tree_hidden_changed(hidden: bool, window: &Window, cx: &mut App) {
    update(window, cx, |layout| layout.tree_hidden = hidden);
}

/// Keeps whether the side panel is hidden.
pub fn side_hidden_changed(hidden: bool, cx: &mut App) {
    keep(cx, |layout| layout.side_hidden = hidden);
}

/// The sections of a pull request's conversation that are folded, in every window.
#[derive(Default)]
struct Folds(Folded);

impl Global for Folds {}

pub fn folded(section: Section, cx: &App) -> bool {
    cx.try_global::<Folds>().is_some_and(|f| f.0.is(section))
}

/// Folds `section` of the conversations, or shows it again, and keeps that.
pub fn toggle_fold(section: Section, cx: &mut App) {
    let folds = cx.default_global::<Folds>();
    folds.0.toggle(section);
    let folded = folds.0;
    keep(cx, |layout| layout.folded = folded);
    cx.refresh_windows();
}

/// Changes the layout to `window`'s size and place and then `change`. A maximized window
/// leaves the size and place as they were, to go back to.
fn update(window: &Window, cx: &mut App, change: impl FnOnce(&mut Layout)) {
    let bounds = window.window_bounds().get_bounds();
    let maximized = window.is_maximized();
    keep(cx, |layout| {
        layout.maximized = maximized;
        // With none kept yet, its own are better than none.
        if !maximized || layout.width < SMALLEST.0 {
            layout.x = f32::from(bounds.origin.x);
            layout.y = f32::from(bounds.origin.y);
            layout.width = f32::from(bounds.size.width);
            layout.height = f32::from(bounds.size.height);
        }
        change(layout);
    });
}

/// Changes the layout by `change`, and writes it shortly after, off the UI thread.
fn keep(cx: &mut App, change: impl FnOnce(&mut Layout)) {
    let Some(saved) = cx.try_global::<Saved>() else {
        return;
    };
    let mut layout = saved.layout.unwrap_or(Layout {
        x: 0.,
        y: 0.,
        width: 0.,
        height: 0.,
        side_width: None,
        tree_width: None,
        conflicts_width: None,
        tree_hidden: false,
        side_hidden: false,
        maximized: false,
        folded: Folded::default(),
    });
    change(&mut layout);
    let writing = saved.writing;
    let saved = cx.global_mut::<Saved>();
    saved.layout = Some(layout);
    if writing {
        return;
    }
    saved.writing = true;
    cx.spawn(async move |cx| {
        cx.background_executor().timer(WRITE_AFTER).await;
        let taken = cx.update(|cx| {
            let saved = cx.global_mut::<Saved>();
            saved.writing = false;
            (saved.path.clone(), saved.layout)
        });
        let (path, Some(layout)) = taken else {
            return;
        };
        let written = cx
            .background_executor()
            .spawn(async move { recent::save_layout(&path, &layout) })
            .await;
        if let Err(error) = written {
            log::warn!("could not keep the window's layout: {error}");
        }
    })
    .detach();
}
