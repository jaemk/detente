//! The app's menus drawn along the top of a window where the platform has no menu bar of its own
//! (Linux, Windows) (WORKSP-1): a button per menu of [`crate::menus`], each opening its items.
//! On macOS the system's menu bar shows them instead.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui::base::POPUP_PRIORITY;
use gpui::base::actions::{SelectLeft, SelectRight};
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::menu::{PopupMenu, PopupMenuItem};
use gpui::component::{ActiveTheme, Selectable, Sizable, h_flex};
use gpui::{
    Action, App, ClickEvent, Context, DismissEvent, Entity, FocusHandle, Focusable, Global,
    MenuItem, MouseButton, SharedString, Subscription, Window, anchored, deferred, div, prelude::*,
    px,
};

/// Whether windows draw the menu bar: everywhere but macOS.
pub const SHOWN: bool = !cfg!(target_os = "macos");

/// The bar's height in pixels.
const HEIGHT: f32 = 28.;

/// What is on of what the menus turn on and off in the window in front, by action name: those
/// items have a check mark ([`crate::menus`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marks(pub Vec<&'static str>);

impl Global for Marks {}

/// The menu items' names without their `...`, with the menu each is in, by action name.
pub fn labels(cx: &App) -> HashMap<&'static str, (String, SharedString)> {
    fn add(
        items: Vec<MenuItem>,
        menu: &SharedString,
        labels: &mut HashMap<&'static str, (String, SharedString)>,
    ) {
        for item in items {
            match item {
                MenuItem::Action { name, action, .. } => {
                    let label = name.trim_end_matches("...").to_owned();
                    labels.insert(action.name(), (label, menu.clone()));
                }
                MenuItem::Submenu(sub) => add(sub.items, menu, labels),
                MenuItem::Separator | MenuItem::SystemMenu(_) => {}
            }
        }
    }
    let mut labels = HashMap::new();
    for menu in crate::menus(cx) {
        add(menu.items, &menu.name, &mut labels);
    }
    labels
}

/// A window's menu bar. An item runs its action where the keyboard focus was when its menu
/// opened, so Save or Next Change reach the view being used, else in the shown view.
pub struct MenuBar {
    /// The menus' names, in the order of [`crate::menus`].
    names: Vec<SharedString>,
    /// The menu open, by its place among them, and its items.
    open: Option<(usize, Entity<PopupMenu>, Subscription)>,
    /// Where the keys were when the bar was used.
    from: Option<FocusHandle>,
    /// Where else an item runs: the shown view, then the window.
    places: Vec<FocusHandle>,
    /// The menus left out (e.g. Conflicts in a review window).
    skip: &'static [&'static str],
    marks: Marks,
}

impl MenuBar {
    pub fn new(cx: &App) -> Self {
        MenuBar {
            names: crate::menus(cx).into_iter().map(|m| m.name).collect(),
            open: None,
            from: None,
            places: Vec::new(),
            skip: &[],
            marks: Marks::default(),
        }
    }

    /// Leaves out the menus named in `skip`, marks what is on, and has items run in the first of
    /// `places` that handles them when nothing does where the keys were.
    pub fn show(&mut self, skip: &'static [&'static str], marks: Marks, places: Vec<FocusHandle>) {
        self.skip = skip;
        self.marks = marks;
        self.places = places;
    }

    /// The name of the open menu.
    pub fn opened(&self) -> Option<&SharedString> {
        self.names.get(self.open.as_ref()?.0)
    }

    /// Opens the menu at `at`, in place of the one open.
    fn open(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_none() {
            self.from = window.focused(cx);
        }
        cx.set_global(self.marks.clone());
        let Some(menu) = crate::menus(cx).into_iter().nth(at) else {
            return;
        };
        let places: Vec<FocusHandle> = self.from.iter().chain(&self.places).cloned().collect();
        // One longer than the window scrolls.
        let most = window.viewport_size().height - px(HEIGHT + 16.);
        let popup = PopupMenu::build(window, cx, |popup, window, cx| {
            let popup = popup.accessibility_label(menu.name).scrollable(true);
            fill(popup.max_h(most), menu.items, &places, window, cx)
        });
        popup.focus_handle(cx).focus(window, cx);
        let closed = cx.subscribe_in(&popup, window, |this, _, _: &DismissEvent, window, cx| {
            this.close(window, cx)
        });
        self.open = Some((at, popup, closed));
        cx.notify();
    }

    /// Closes the open menu, giving the keys back unless an item took them elsewhere.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, popup, _)) = self.open.take() else {
            return;
        };
        let taken = window.focused(cx).is_some()
            && !(popup.read(cx).focus_handle(cx)).contains_focused(window, cx);
        if let Some(from) = self.from.take().filter(|_| !taken) {
            from.focus(window, cx);
        }
        cx.notify();
    }

    /// Opens the menu at `at`, or closes it when it is the one open.
    fn toggle(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.open.as_ref().is_some_and(|open| open.0 == at) {
            true => self.close(window, cx),
            false => self.open(at, window, cx),
        }
    }

    /// Opens the menu `by` after the open one, wrapping.
    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.shown();
        let open = self.open.as_ref().map(|open| open.0);
        if let Some(at) = shown.iter().position(|at| Some(*at) == open) {
            let next = (at as isize + by).rem_euclid(shown.len() as isize);
            self.open(shown[next as usize], window, cx);
        }
    }

    /// The menus drawn, by their place among all.
    fn shown(&self) -> Vec<usize> {
        let menus = self.names.iter().enumerate();
        menus
            .filter(|(_, name)| !self.skip.contains(&name.as_ref()))
            .map(|(at, _)| at)
            .collect()
    }
}

impl Render for MenuBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (border, bg) = (cx.theme().border, cx.theme().title_bar);
        let menus = self.shown().into_iter().map(|at| {
            let name = self.names[at].clone();
            let open = self.open.as_ref().filter(|open| open.0 == at);
            let popup = open.map(|open| open.1.clone());
            div()
                .id(("menu", at))
                .debug_selector({
                    let name = name.clone();
                    move || format!("menu-{name}")
                })
                .relative()
                // With one open, the menu under the mouse is.
                .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                    if *over && this.open.as_ref().is_some_and(|open| open.0 != at) {
                        this.open(at, window, cx);
                    }
                }))
                .child(
                    Button::new("name")
                        .ghost()
                        .xsmall()
                        .label(name)
                        .selected(popup.is_some())
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.toggle(at, window, cx);
                            }),
                        )
                        // Pressed with the keyboard: the mouse opened it above.
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            if !matches!(event, ClickEvent::Mouse(_)) {
                                this.toggle(at, window, cx);
                            }
                        })),
                )
                .children(popup.map(|popup| {
                    let below = anchored().anchor(gpui::Anchor::TopLeft);
                    let below = below.snap_to_window_with_margin(px(8.));
                    deferred(below.child(div().occlude().pt_1().child(popup)))
                        .with_priority(POPUP_PRIORITY)
                }))
        });
        h_flex()
            .id("menu-bar")
            .on_action(cx.listener(|this, _: &SelectLeft, window, cx| this.step(-1, window, cx)))
            .on_action(cx.listener(|this, _: &SelectRight, window, cx| this.step(1, window, cx)))
            .flex_none()
            .w_full()
            .h(px(HEIGHT))
            .px_1()
            .gap_0p5()
            .border_b_1()
            .border_color(border)
            .bg(bg)
            .children(menus)
    }
}

/// `popup` with `items`, each run in the first of `places` that handles it; those nothing there
/// handles are disabled. A submenu opens beside its item.
fn fill(
    mut popup: PopupMenu,
    items: Vec<MenuItem>,
    places: &[FocusHandle],
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    for item in items {
        popup = match item {
            MenuItem::Action {
                name,
                action,
                checked,
                ..
            } => {
                let mut places = places.iter();
                let place = places
                    .find(|place| window.is_action_available_in(action.as_ref(), place, cx))
                    .cloned();
                let keys = keys(action.as_ref(), place.as_ref(), window, cx);
                let row = {
                    let name = name.clone();
                    move |_: &mut Window, cx: &mut App| row(name.clone(), keys.clone(), cx)
                };
                popup.item(
                    PopupMenuItem::element(row)
                        .accessibility_label(name)
                        .checked(checked)
                        .disabled(place.is_none())
                        .on_click(move |_, window, cx| {
                            if let Some(place) = &place {
                                place.focus(window, cx);
                            }
                            window.dispatch_action(action.boxed_clone(), cx);
                        }),
                )
            }
            MenuItem::Separator => popup.separator(),
            MenuItem::Submenu(menu) => {
                let places = places.to_vec();
                let items = RefCell::new(Some(menu.items));
                popup.submenu(menu.name, window, cx, move |popup, window, cx| {
                    let items = items.borrow_mut().take().unwrap_or_default();
                    fill(popup, items, &places, window, cx)
                })
            }
            MenuItem::SystemMenu(_) => popup,
        };
    }
    popup
}

/// An item's `name`, with its keys at the end of the row. The kit's own items show only the
/// first key of a chord.
fn row(name: SharedString, keys: Option<String>, cx: &App) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let keys = keys.map(|keys| {
        div()
            .debug_selector(|| format!("keys-{name}-{keys}"))
            .flex_none()
            .text_xs()
            .text_color(muted)
            .child(keys)
    });
    h_flex()
        .debug_selector(|| format!("item-{name}"))
        .flex_1()
        .gap_4()
        .justify_between()
        .whitespace_nowrap()
        .child(name)
        .children(keys)
}

/// The keys of `action` at `place`, else those it has in another view: a disabled item says its
/// keys too.
fn keys(
    action: &dyn Action,
    place: Option<&FocusHandle>,
    window: &Window,
    cx: &App,
) -> Option<String> {
    let here = place.and_then(|place| window.bindings_for_action_in(action, place).pop());
    let vim = crate::settings::settings(cx).vim;
    let elsewhere = || {
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        let of_vim = |binding: &gpui::KeyBinding| {
            (binding.predicate()).is_some_and(|context| context.to_string().contains("Vim"))
        };
        let mut bindings = keymap.bindings_for_action(action).rev();
        bindings.find(|binding| vim || !of_vim(binding)).cloned()
    };
    let binding = here.or_else(elsewhere)?;
    Some(crate::palette::binding_text(&binding, cx))
}
