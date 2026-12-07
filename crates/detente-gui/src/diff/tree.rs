//! The file list as a tree of directories (REVIEW-3).

use std::path::{Path, PathBuf};

use gpui::{App, Context};

use super::DiffView;

/// A row of the file list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListRow {
    /// Directory `path`, `depth` directories deep, and whether its files are hidden.
    Dir {
        path: PathBuf,
        depth: usize,
        collapsed: bool,
    },
    /// File `index` of `files`, `depth` directories deep.
    File { index: usize, depth: usize },
}

impl DiffView {
    /// The file list's rows: the listed files, or as a tree, each directory before its files
    /// with the files of collapsed ones left out.
    pub fn list_rows(&self, cx: &App) -> Vec<ListRow> {
        let listed = self.listed(cx);
        if !self.tree {
            return listed
                .into_iter()
                .map(|index| ListRow::File { index, depth: 0 })
                .collect();
        }
        let mut rows = Vec::new();
        let mut open: Vec<PathBuf> = Vec::new();
        for index in listed {
            let parents: Vec<&Path> = self.files[index]
                .path
                .ancestors()
                .skip(1)
                .filter(|p| !p.as_os_str().is_empty())
                .collect();
            // Close the directories this file is not in, then open its others.
            open.retain(|dir| parents.contains(&dir.as_path()));
            for dir in parents.into_iter().rev() {
                if open.iter().any(|o| o == dir) {
                    continue;
                }
                let hidden = open.iter().any(|o| self.collapsed_dirs.contains(o));
                if !hidden {
                    rows.push(ListRow::Dir {
                        path: dir.to_path_buf(),
                        depth: open.len(),
                        collapsed: self.collapsed_dirs.contains(dir),
                    });
                }
                open.push(dir.to_path_buf());
            }
            if !open.iter().any(|o| self.collapsed_dirs.contains(o)) {
                rows.push(ListRow::File {
                    index,
                    depth: open.len(),
                });
            }
        }
        rows
    }

    /// Shows the file list as a tree, or flat.
    pub fn set_tree(&mut self, tree: bool, cx: &mut Context<Self>) {
        self.tree = tree;
        self.reveal_selected(cx);
        cx.notify();
    }

    /// Collapses directory `dir` of the tree, or expands it.
    pub fn toggle_dir(&mut self, dir: &Path, cx: &mut Context<Self>) {
        if !self.collapsed_dirs.remove(dir) {
            self.collapsed_dirs.insert(dir.to_path_buf());
        }
        cx.notify();
    }

    /// Expands the directories the shown file is in, and scrolls the list to it.
    pub(super) fn reveal_selected(&mut self, cx: &App) {
        if let Some(file) = self.files.get(self.selected) {
            for dir in file.path.ancestors().skip(1) {
                self.collapsed_dirs.remove(dir);
            }
        }
        let selected = self.selected;
        let rows = self.list_rows(cx);
        if let Some(at) = rows
            .iter()
            .position(|r| matches!(r, ListRow::File { index, .. } if *index == selected))
        {
            self.list.scroll_to_item(at, gpui::ScrollStrategy::Nearest);
        }
    }
}
