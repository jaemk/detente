//! The file tree (WORKSP-13): the shown repository's files as a collapsible tree on the window's
//! left, collapsible to a strip.

use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

use detente_core::filetree::{self, Row};
use detente_core::git::Repo;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui::{
    AnyElement, Context, ScrollStrategy, SharedString, UniformListScrollHandle, Window, div,
    prelude::*, px, uniform_list,
};

use crate::workspace::Workspace;

/// The tree's width until dragged.
pub const TREE_WIDTH: f32 = 240.;

/// The narrowest the tree is dragged to.
pub const MIN_TREE_WIDTH: f32 = 140.;

/// The tree's edge, being dragged to resize it.
#[derive(Clone)]
pub struct DraggedTree;

impl Render for DraggedTree {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// What the file tree shows and which of its directories are open.
pub struct FileTree {
    /// Whether the tree is collapsed to a strip.
    pub hidden: bool,
    /// The tree's width in pixels, set by dragging its edge.
    pub width: f32,
    /// The repository root and revision `files` are of; `None` for the work tree.
    shown: Option<(PathBuf, Option<String>)>,
    /// Every file of the repository, from its root.
    files: Vec<PathBuf>,
    /// The directories that are open, from the repository root.
    pub expanded: HashSet<PathBuf>,
    /// What the tree lists: `files` with the open directories' contents.
    rows: Vec<Row>,
    /// The file the tree last opened the directories of, so one the user closed stays closed.
    revealed: Option<PathBuf>,
    /// The work tree's changed files and their marks (`Repo::status`); empty for a revision.
    pub marks: BTreeMap<PathBuf, char>,
    /// The directories holding a changed file.
    changed_dirs: HashSet<PathBuf>,
    /// Why the files could not be listed.
    error: Option<String>,
    scroll: UniformListScrollHandle,
}

impl Default for FileTree {
    fn default() -> Self {
        FileTree {
            hidden: false,
            width: TREE_WIDTH,
            shown: None,
            files: Vec::new(),
            expanded: HashSet::new(),
            rows: Vec::new(),
            revealed: None,
            marks: BTreeMap::new(),
            changed_dirs: HashSet::new(),
            error: None,
            scroll: UniformListScrollHandle::new(),
        }
    }
}

impl FileTree {
    /// What the tree lists now.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    fn rebuild(&mut self) {
        self.rows = filetree::rows(&self.files, &self.expanded);
    }
}

impl Workspace {
    /// Sets the tree's width, kept between [`MIN_TREE_WIDTH`] and half of the window.
    pub fn set_tree_width(&mut self, width: f32, window: &Window, cx: &mut Context<Self>) {
        let most = (f32::from(window.viewport_size().width) * 0.5).max(MIN_TREE_WIDTH);
        self.tree.width = width.clamp(MIN_TREE_WIDTH, most);
        cx.notify();
    }

    /// Collapses the file tree to a strip, or shows it again.
    pub fn toggle_file_tree(&mut self, cx: &mut Context<Self>) {
        self.tree.hidden = !self.tree.hidden;
        cx.notify();
    }

    /// Opens or closes a directory of the tree.
    pub fn toggle_tree_dir(&mut self, dir: &Path, cx: &mut Context<Self>) {
        if !self.tree.expanded.remove(dir) {
            self.tree.expanded.insert(dir.to_path_buf());
        }
        self.tree.rebuild();
        cx.notify();
    }

    /// Closes every directory of the tree.
    pub fn collapse_file_tree(&mut self, cx: &mut Context<Self>) {
        self.tree.expanded.clear();
        self.tree.rebuild();
        cx.notify();
    }

    /// Opens every directory of the tree.
    pub fn expand_file_tree(&mut self, cx: &mut Context<Self>) {
        self.tree.expanded = filetree::directories(&self.tree.files);
        self.tree.rebuild();
        cx.notify();
    }

    /// Lists the files again.
    pub fn refresh_file_tree(&mut self, cx: &mut Context<Self>) {
        self.tree.shown = None;
        cx.notify();
    }

    /// The repository, revision, and path of the view shown in the focused pane.
    fn tree_subject(&self, cx: &gpui::App) -> Option<(PathBuf, Option<String>, PathBuf)> {
        let pane = self.panes().into_iter().find(|p| p.id == self.focused)?;
        let tab = pane.tabs.get(pane.active)?;
        let info = self.info(tab, cx);
        // A diff or a pull request is of the work tree here; only a code view of a revision
        // lists that revision's files.
        let rev = match (&tab.view, info.rev) {
            (crate::workspace::View::Code(_), rev) => rev,
            _ => None,
        };
        Some((info.repo, rev, info.path))
    }

    /// Lists the files of the shown view's repository when that changed, and opens the
    /// directories of its file once, so the tree shows where it is.
    pub(crate) fn sync_file_tree(&mut self, cx: &gpui::App) {
        let Some((root, rev, path)) = self.tree_subject(cx) else {
            return;
        };
        let key = (root.clone(), rev);
        if self.tree.shown.as_ref() != Some(&key) {
            let same_repo = self.tree.shown.as_ref().is_some_and(|(r, _)| *r == root);
            let listed = Repo::discover(&root).and_then(|repo| {
                let files = repo.files(key.1.as_deref())?;
                // A revision has no changes to mark.
                let marks = match key.1 {
                    None => repo.status()?,
                    Some(_) => BTreeMap::new(),
                };
                Ok((files, marks))
            });
            match listed {
                Ok((files, marks)) => {
                    self.tree.files = files;
                    self.tree.changed_dirs = marks
                        .keys()
                        .flat_map(|path| filetree::parents(path))
                        .collect();
                    self.tree.marks = marks;
                    self.tree.error = None;
                }
                Err(error) => {
                    self.tree.files.clear();
                    self.tree.marks.clear();
                    self.tree.changed_dirs.clear();
                    self.tree.error = Some(error.to_string());
                }
            }
            if !same_repo {
                self.tree.expanded.clear();
                self.tree.revealed = None;
            }
            self.tree.shown = Some(key);
            self.tree.rebuild();
        }
        if self.tree.revealed.as_deref() != Some(path.as_path()) {
            self.tree.expanded.extend(filetree::parents(&path));
            self.tree.revealed = Some(path.clone());
            self.tree.rebuild();
            if let Some(at) = self.tree.rows.iter().position(|r| r.path == path) {
                self.tree.scroll.scroll_to_item(at, ScrollStrategy::Center);
            }
        }
    }

    /// Shows the file `path` of the tree, from the repository root, in the focused pane.
    pub fn open_from_tree(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some((root, rev, _)) = self.tree_subject(cx) else {
            return;
        };
        let result = Repo::discover(&root)
            .map_err(|e| e.to_string())
            .and_then(|repo| self.open(repo, rev, path, None, None, window, cx));
        if let Err(error) = result {
            log::warn!("{error}");
        }
    }

    /// The tree, or the strip it is collapsed to; `None` before any view is shown.
    pub(crate) fn file_tree_panel(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.tree_subject(cx)?;
        let theme = cx.theme();
        let (border, sidebar, muted) = (theme.border, theme.sidebar, theme.muted_foreground);
        let column = v_flex()
            .id("file-tree")
            .relative()
            .h_full()
            .flex_none()
            .bg(sidebar)
            .border_r_1()
            .border_color(border);
        if self.tree.hidden {
            return Some(
                column
                    .w(px(28.))
                    .child(
                        Button::new("show-tree")
                            .ghost()
                            .xsmall()
                            .label(">")
                            .tooltip("Show the file tree")
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_file_tree(cx))),
                    )
                    .into_any_element(),
            );
        }
        let shown = self.tree_subject(cx).map(|(_, _, path)| path);
        let rows = self.tree.rows.clone();
        let list = if let Some(error) = &self.tree.error {
            div()
                .p_2()
                .text_sm()
                .text_color(muted)
                .child(error.clone())
                .into_any_element()
        } else {
            uniform_list(
                "tree-rows",
                rows.len(),
                cx.processor(move |this, range: Range<usize>, _window, cx| {
                    range
                        .filter_map(|at| rows.get(at))
                        .map(|row| this.tree_row(row, shown.as_deref(), cx))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.tree.scroll)
            .flex_1()
            .py_1()
            .into_any_element()
        };
        Some(
            column
                .w(px(self.tree.width))
                .child(
                    div()
                        .id("tree-resize")
                        .absolute()
                        .top_0()
                        .right(px(-3.))
                        .h_full()
                        .w(px(6.))
                        .cursor_col_resize()
                        .hover(|d| d.bg(muted.opacity(0.3)))
                        .on_drag(DraggedTree, |tree, _, _, cx| cx.new(|_| tree.clone())),
                )
                .child(
                    h_flex()
                        .justify_between()
                        .px_2()
                        .pt_1()
                        .text_sm()
                        .text_color(muted)
                        .child("Files")
                        .child(
                            h_flex()
                                .gap_1()
                                .child(
                                    Button::new("expand-tree")
                                        .ghost()
                                        .xsmall()
                                        .label("Expand")
                                        .tooltip("Open every directory")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.expand_file_tree(cx)),
                                        ),
                                )
                                .child(
                                    Button::new("collapse-tree")
                                        .ghost()
                                        .xsmall()
                                        .label("Collapse")
                                        .tooltip("Close every directory")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.collapse_file_tree(cx)
                                        })),
                                )
                                .child(
                                    Button::new("refresh-tree")
                                        .ghost()
                                        .xsmall()
                                        .label("Refresh")
                                        .tooltip("List the files again")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.refresh_file_tree(cx)
                                            }),
                                        ),
                                )
                                .child(
                                    Button::new("hide-tree")
                                        .ghost()
                                        .xsmall()
                                        .label("<")
                                        .tooltip("Collapse the file tree")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.toggle_file_tree(cx)),
                                        ),
                                ),
                        ),
                )
                .child(list)
                .into_any_element(),
        )
    }

    fn tree_row(&self, row: &Row, shown: Option<&Path>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, active) = (theme.muted_foreground, theme.list_active);
        // Changed files are colored by their mark, and directories holding one like a change.
        let mark = self.tree.marks.get(&row.path).copied();
        let color = |mark: char| match mark {
            'A' | '?' => theme.success,
            'D' | 'U' => theme.danger,
            'R' => theme.info,
            _ => theme.warning,
        };
        let changed = mark.map(color).or_else(|| {
            (row.dir && self.tree.changed_dirs.contains(&row.path)).then_some(theme.warning)
        });
        let mark = mark.map(|m| {
            div()
                .flex_none()
                .ml_auto()
                .text_xs()
                .text_color(color(m))
                .child(m.to_string())
        });
        let path = row.path.clone();
        let current = !row.dir && shown == Some(row.path.as_path());
        let base = h_flex()
            .id(SharedString::from(format!("tree-{}", row.path.display())))
            .w_full()
            .gap_1()
            .px_2()
            .pl(px(8. + 12. * row.depth as f32))
            .cursor_pointer()
            .when(current, |d| d.bg(active));
        let name = div()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .when_some(changed, |d, color| d.text_color(color))
            .child(if row.dir {
                format!("{}/", row.name)
            } else {
                row.name.clone()
            });
        if row.dir {
            base.text_color(muted)
                .child(
                    div()
                        .flex_none()
                        .w(px(10.))
                        .child(if row.open { "v" } else { ">" }),
                )
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_tree_dir(&path, cx)))
                .into_any_element()
        } else {
            base.child(div().flex_none().w(px(10.)))
                .child(name)
                .children(mark)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_from_tree(path.clone(), window, cx)
                }))
                .into_any_element()
        }
    }
}
