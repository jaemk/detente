//! The app's menus drawn along the top of a window where the platform has no menu bar of its own
//! (Linux, Windows) (WORKSP-1): a button per menu of [`crate::menus`], each opening its items.
//! On macOS the system's menu bar shows them instead.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::component::button::{Button, ButtonVariants};
use gpui::component::menu::{DropdownMenu, PopupMenu};
use gpui::component::{ActiveTheme, Sizable, h_flex};
use gpui::{AnyElement, App, FocusHandle, MenuItem, Window, div, prelude::*, px};

/// Whether windows draw the menu bar: everywhere but macOS.
pub const SHOWN: bool = !cfg!(target_os = "macos");

/// A window's menu bar. An item runs its action where the keyboard focus was when its menu
/// opened, so Save or Next Change reach the view being used.
#[derive(Clone, Default)]
pub struct MenuBar {
    focus: Rc<RefCell<Option<FocusHandle>>>,
}

impl MenuBar {
    /// The bar's row, or `None` where the platform shows the menus.
    /// Menus named in `skip` are left out (e.g. Conflicts in a review window).
    pub fn render(&self, skip: &[&str], cx: &App) -> Option<AnyElement> {
        if !SHOWN {
            return None;
        }
        let theme = cx.theme();
        let menus = crate::menus(cx).into_iter().enumerate();
        let shown = menus.filter(|(_, menu)| !skip.contains(&menu.name.as_ref()));
        let buttons = shown.map(|(i, menu)| {
            let focus = self.focus.clone();
            let opened = self.focus.clone();
            let name = menu.name.clone();
            div()
                // Before the menu takes the focus: where it was.
                .capture_any_mouse_down(move |_, window: &mut Window, cx| {
                    *opened.borrow_mut() = window.focused(cx);
                })
                .child(
                    Button::new(("menu", i))
                        .ghost()
                        .xsmall()
                        .label(name)
                        .dropdown_menu(move |popup, window, cx| {
                            let items = crate::menus(cx)
                                .into_iter()
                                .nth(i)
                                .map(|menu| menu.items)
                                .unwrap_or_default();
                            let focus = focus.borrow().clone();
                            fill(popup, items, focus, window, cx)
                        }),
                )
        });
        Some(
            h_flex()
                .id("menu-bar")
                .flex_none()
                .h(px(28.))
                .px_1()
                .gap_0p5()
                .border_b_1()
                .border_color(theme.border)
                .bg(theme.title_bar)
                .children(buttons)
                .into_any_element(),
        )
    }
}

/// `popup` with `items`, whose actions go to `focus` when there is one; those nothing there
/// handles are disabled. A submenu opens beside its item.
fn fill(
    mut popup: PopupMenu,
    items: Vec<MenuItem>,
    focus: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut gpui::Context<PopupMenu>,
) -> PopupMenu {
    if let Some(focus) = &focus {
        popup = popup.action_context(focus.clone());
    }
    for item in items {
        popup = match item {
            MenuItem::Action { name, action, .. } => {
                let available = match &focus {
                    Some(focus) => window.is_action_available_in(action.as_ref(), focus, cx),
                    None => window.is_action_available(action.as_ref(), cx),
                };
                popup.menu_with_disabled(name, action, !available)
            }
            MenuItem::Separator => popup.separator(),
            MenuItem::Submenu(menu) => {
                let focus = focus.clone();
                let items = std::cell::RefCell::new(Some(menu.items));
                popup.submenu(menu.name, window, cx, move |popup, window, cx| {
                    let items = items.borrow_mut().take().unwrap_or_default();
                    fill(popup, items, focus.clone(), window, cx)
                })
            }
            MenuItem::SystemMenu(_) => popup,
        };
    }
    popup
}
