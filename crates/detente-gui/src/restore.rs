//! A repository's tabs kept between runs (WORKSP-1): the window the user opened on it writes
//! its panes and tabs as they change, and opening the repository again shows them.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use detente_core::filetree::Row;
use detente_core::recent::{self, Reopen, SavedNode, SavedTab, SavedTabs};
use gpui::component::ActiveTheme as _;
use gpui::component::resizable::ResizableState;
use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Global, InteractiveElement, IntoElement,
    ParentElement, Render, Styled, WeakEntity, Window, div, px,
};

use crate::workspace::{Node, Pane, Tab, View, Workspace};

/// How long after a change the tabs are written.
const WRITE_AFTER: Duration = Duration::from_millis(500);

/// The directory the tabs are kept in. Only the app sets it (`init`); in tests nothing is kept
/// unless a test sets one.
struct TabsDir(PathBuf);

impl Global for TabsDir {}

/// Keeps tabs in the user's directory (`recent::tabs_dir`).
pub fn init(cx: &mut App) {
    if let Some(dir) = recent::tabs_dir() {
        init_at(dir, cx);
    }
}

/// Keeps tabs in `dir`.
pub fn init_at(dir: PathBuf, cx: &mut App) {
    cx.set_global(TabsDir(dir));
    // Quitting closes no window first.
    cx.on_app_quit(|cx| {
        for workspace in crate::instance::workspaces(cx) {
            let workspace = workspace.read(cx);
            workspace.write_tabs_now(cx);
            for diff in workspace.tabs().filter_map(|tab| tab.view.diff()) {
                diff.read(cx).note_left(cx);
            }
        }
        async {}
    })
    .detach();
}

/// The repository a window keeps its tabs for.
pub(crate) struct Kept {
    root: PathBuf,
    /// The tabs, and the file tree's rows, as they were last drawn.
    latest: SavedTabs,
    rows: Rc<[Row]>,
    /// Whether a write is waiting.
    writing: bool,
}

/// A kept tab not read yet: a diff or pull request is read when it is first shown.
pub struct Waiting {
    pub what: Reopen,
    pub title: String,
    pub(crate) focus: FocusHandle,
    workspace: WeakEntity<Workspace>,
    /// Whether reading has started.
    waking: bool,
}

impl Render for Waiting {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.waking {
            self.waking = true;
            let (tab, workspace) = (cx.entity(), self.workspace.clone());
            window.defer(cx, move |window, cx| {
                let _ = workspace.update(cx, |ws, cx| ws.wake(tab, window, cx));
            });
        }
        div()
            .track_focus(&self.focus)
            .debug_selector(|| "waiting".into())
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(cx.theme().muted_foreground)
            .child("Reading...")
    }
}

impl Workspace {
    /// Shows the tabs kept for the repository at `root` in this window, which has none, and has
    /// the directories open that were in its file tree: whether there were any tabs. Files and
    /// issues are read now; diffs and pull requests when first shown.
    pub(crate) fn restore_tabs(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(saved) = cx
            .try_global::<TabsDir>()
            .and_then(|dir| recent::load_tabs(&dir.0, root))
        else {
            return false;
        };
        self.tree.expand_in(root, saved.expanded);
        let mut waiting = Vec::new();
        let Some(tree) = self.build_saved(saved.layout, &mut waiting, cx) else {
            return false;
        };
        self.root = tree;
        let panes = self.panes();
        let focused = panes.get(saved.focused).or(panes.first());
        if let Some((pane, index)) = focused.map(|p| (p.id, p.active)) {
            self.activate(pane, index, window, cx);
        }
        for tab in waiting {
            let now = matches!(
                tab.read(cx).what,
                Reopen::Code { .. } | Reopen::Issue { .. } | Reopen::Run { .. }
            );
            if now {
                tab.update(cx, |tab, _| tab.waking = true);
                self.wake(tab, window, cx);
            }
        }
        true
    }

    /// The panes of `saved`, with a [`Waiting`] view for each tab, also added to `waiting`.
    fn build_saved(
        &mut self,
        saved: SavedNode,
        waiting: &mut Vec<Entity<Waiting>>,
        cx: &mut Context<Self>,
    ) -> Option<Node> {
        match saved {
            SavedNode::Pane { tabs, active } => {
                if tabs.is_empty() {
                    return None;
                }
                let workspace = cx.entity().downgrade();
                let tabs: Vec<Tab> = tabs
                    .into_iter()
                    .map(|SavedTab { what, title }| {
                        let focus = cx.focus_handle();
                        let workspace = workspace.clone();
                        let tab = cx.new(|_| Waiting {
                            what,
                            title,
                            focus,
                            workspace,
                            waking: false,
                        });
                        waiting.push(tab.clone());
                        Tab {
                            id: self.take_view_id(),
                            view: View::Waiting(tab),
                        }
                    })
                    .collect();
                let active = active.min(tabs.len() - 1);
                Some(Node::Pane(Pane::new(self.take_pane_id(), tabs, active)))
            }
            SavedNode::Split {
                split,
                children,
                sizes,
            } => {
                let mut children: Vec<Node> = children
                    .into_iter()
                    .filter_map(|child| self.build_saved(child, waiting, cx))
                    .collect();
                if children.len() < 2 {
                    return children.pop();
                }
                let id = self.split_id();
                // They are fitted to the window as it is now, and are of no use for fewer.
                if sizes.len() == children.len() && !sizes.contains(&0) {
                    let state = cx.new(|cx| {
                        let mut state = ResizableState::default();
                        for size in sizes {
                            state.insert_panel(Some(px(size as f32)), None, cx);
                        }
                        state
                    });
                    self.splits.insert(id, state);
                }
                Some(Node::Split {
                    id,
                    direction: split,
                    children,
                })
            }
        }
    }

    /// The window's panes and tabs that can be shown again, as kept for `root`, without the
    /// file tree's open directories.
    fn saved_tabs(&self, root: &Path, cx: &App) -> SavedTabs {
        fn walk(ws: &Workspace, node: &Node, cx: &App) -> SavedNode {
            match node {
                Node::Pane(pane) => {
                    let mut tabs = Vec::new();
                    let mut active = 0;
                    for (index, tab) in pane.tabs.iter().enumerate() {
                        let Some(what) = crate::reopen::of(&tab.view, cx) else {
                            continue;
                        };
                        if index == pane.active {
                            active = tabs.len();
                        }
                        let label = tab.view.label(cx);
                        // Unsaved edits are not kept, nor their mark.
                        let title = label.strip_suffix(" *").unwrap_or(&label).to_owned();
                        tabs.push(SavedTab { what, title });
                    }
                    SavedNode::Pane { tabs, active }
                }
                Node::Split {
                    id,
                    direction,
                    children,
                } => SavedNode::Split {
                    split: *direction,
                    children: children.iter().map(|c| walk(ws, c, cx)).collect(),
                    sizes: (ws.splits.get(id).into_iter())
                        .flat_map(|state| state.read(cx).sizes())
                        .map(|size| size.as_f32().round() as u32)
                        .collect(),
                },
            }
        }
        let panes = self.panes();
        SavedTabs {
            root: root.to_path_buf(),
            layout: walk(self, &self.root, cx),
            expanded: Vec::new(),
            focused: panes.iter().position(|p| p.id == self.focused).unwrap_or(0),
        }
    }

    /// The repository this window is on: the one it keeps its tabs for, else the one its file
    /// tree lists.
    pub(crate) fn repository(&self) -> Option<&Path> {
        (self.kept.as_ref().map(|kept| kept.root.as_path())).or_else(|| self.tree.root())
    }

    /// Whether this window keeps its tabs for the repository at `root`.
    pub(crate) fn keeps_tabs_of(&self, root: &Path) -> bool {
        self.kept.as_ref().is_some_and(|kept| kept.root == root)
    }

    /// Keeps this window's tabs for the repository at `root` from now on.
    pub(crate) fn keep_tabs_of(&mut self, root: &Path, cx: &App) {
        if !cx.has_global::<TabsDir>() {
            return;
        }
        self.kept = Some(Kept {
            root: root.to_path_buf(),
            latest: self.saved_tabs(root, cx),
            rows: self.tree.rows.clone(),
            writing: false,
        });
    }

    /// Writes the window's tabs shortly after they change, off the UI thread.
    pub(crate) fn keep_tabs(&mut self, cx: &mut Context<Self>) {
        let Some(kept) = &self.kept else {
            return;
        };
        let now = self.saved_tabs(&kept.root, cx);
        let Some(kept) = &mut self.kept else {
            return;
        };
        if kept.latest == now && Rc::ptr_eq(&kept.rows, &self.tree.rows) {
            return;
        }
        (kept.latest, kept.rows) = (now, self.tree.rows.clone());
        if kept.writing {
            return;
        }
        kept.writing = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WRITE_AFTER).await;
            let Ok(Some((dir, latest))) = this.update(cx, |this, cx| {
                let kept = this.kept.as_mut()?;
                kept.writing = false;
                let dir = cx.try_global::<TabsDir>()?.0.clone();
                let mut latest = kept.latest.clone();
                latest.expanded = this.tree.expanded_in(&latest.root);
                Some((dir, latest))
            }) else {
                return;
            };
            let written = cx
                .background_executor()
                .spawn(async move { recent::save_tabs(&dir, &latest) })
                .await;
            if let Err(error) = written {
                log::warn!("could not keep the tabs: {error}");
            }
        })
        .detach();
    }

    /// Writes the window's tabs as they are, as it closes: the cursor may have moved since they
    /// were last drawn.
    pub(crate) fn write_tabs_now(&self, cx: &App) {
        let (Some(kept), Some(dir)) = (&self.kept, cx.try_global::<TabsDir>()) else {
            return;
        };
        let mut now = self.saved_tabs(&kept.root, cx);
        now.expanded = self.tree.expanded_in(&kept.root);
        if let Err(error) = recent::save_tabs(&dir.0, &now) {
            log::warn!("could not keep the tabs: {error}");
        }
    }
}
