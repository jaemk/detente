//! The hidden work trees language servers read a pull request's code in (NAVIGA-8): each view that
//! has one holds it, and the last to let go of it ends its servers and removes it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use detente_core::git::Repo;
use detente_core::hidden_trees::{self, HiddenTree};
use gpui::{App, AppContext as _, BorrowAppContext as _, Global, Task};

/// A repository's root and a commit's id.
type Key = (PathBuf, String);

/// The hidden trees in use, by what is checked out in each.
#[derive(Default)]
pub struct HiddenTrees {
    /// Where they are made; none is known in tests that give none.
    dir: Option<PathBuf>,
    held: HashMap<Key, Held>,
}

struct Held {
    tree: HiddenTree,
    views: usize,
}

impl Global for HiddenTrees {}

impl HiddenTrees {
    /// Trees made under `dir`.
    pub fn at(dir: PathBuf) -> HiddenTrees {
        HiddenTrees {
            dir: Some(dir),
            held: HashMap::new(),
        }
    }
}

/// Makes hidden trees under the cache directory, and removes those an earlier run left there.
pub fn init(cx: &mut App) {
    let Some(dir) = hidden_trees::dir() else {
        return;
    };
    cx.set_global(HiddenTrees::at(dir.clone()));
    clean(dir, cx);
}

fn clean(dir: PathBuf, cx: &App) {
    cx.background_spawn(async move {
        for error in hidden_trees::clean(&dir) {
            log::warn!("{error}");
        }
    })
    .detach();
}

/// The directory a language server reads the files of `repo` in revision `rev` in: the work
/// tree when `None`, and the hidden tree of a commit that has one.
pub fn root(repo: &Repo, rev: Option<&str>, cx: &App) -> Option<PathBuf> {
    root_at(repo.root(), rev, cx)
}

/// [`root`] of the repository at `work_tree`.
pub(crate) fn root_at(work_tree: &Path, rev: Option<&str>, cx: &App) -> Option<PathBuf> {
    let Some(rev) = rev else {
        return Some(work_tree.to_owned());
    };
    let trees = cx.try_global::<HiddenTrees>()?;
    // Asked each frame and poll: mostly there are none.
    if trees.held.is_empty() {
        return None;
    }
    let held = trees.held.get(&(work_tree.to_owned(), rev.to_owned()))?;
    Some(held.tree.root().to_owned())
}

/// Has `commit` of `repo` checked out in a hidden tree, held for a view until it is
/// [`release`]d, in place of `from`, which the view held. A tree no other view holds is kept
/// with its servers, its files replaced, so they need not start again. On an error the view
/// holds neither.
pub fn hold(
    repo: &Repo,
    commit: &str,
    from: Option<String>,
    cx: &mut App,
) -> Task<Result<(), String>> {
    let key = (repo.root().to_owned(), commit.to_owned());
    if let Some(held) = cx.default_global::<HiddenTrees>().held.get_mut(&key) {
        held.views += 1;
        if let Some(from) = from {
            release(repo.root(), &from, cx);
        }
        return Task::ready(Ok(()));
    }
    let Some(dir) = cx.default_global::<HiddenTrees>().dir.clone() else {
        if let Some(from) = from {
            release(repo.root(), &from, cx);
        }
        return Task::ready(Err("no cache directory is known".into()));
    };
    let kept = from.and_then(|from| let_go(repo.root(), &from, cx));
    let servers = crate::lsp::servers(cx);
    let kept_root = kept.as_ref().map(|tree| tree.root().to_owned());
    if let Some(root) = &kept_root {
        crate::lsp::forget_shown(root, cx);
    }
    let work = {
        let (repo, commit, dir, servers) =
            (repo.clone(), key.1.clone(), dir.clone(), servers.clone());
        crate::busy::read("Checking out the pull request's code...", cx, async move {
            let Some(tree) = kept else {
                return HiddenTree::check_out(&repo, &commit, &dir);
            };
            tree.switch(&commit)?;
            // The views give the servers the files as they are now.
            for client in servers.iter().flat_map(|s| s.clients(tree.root())) {
                if let Err(error) = client.close_all() {
                    log::debug!("language server: {error}");
                }
            }
            Ok(tree)
        })
    };
    cx.spawn(async move |cx| {
        let made = work.await;
        cx.update(|cx| match made {
            Ok(tree) => {
                let trees = cx.default_global::<HiddenTrees>();
                match trees.held.get_mut(&key) {
                    // Another view had it checked out meanwhile.
                    Some(held) => {
                        held.views += 1;
                        end(tree, cx);
                    }
                    None => {
                        trees.held.insert(key, Held { tree, views: 1 });
                        crate::lsp::check_disk(cx);
                    }
                }
                Ok(())
            }
            Err(error) => {
                // The tree itself is no longer held, or not yet: one cancelled is left for the
                // next run.
                if let Some(root) = kept_root {
                    crate::lsp::stop_root(&root, cx).detach();
                }
                clean(dir, cx);
                Err(error)
            }
        })
    })
}

/// Lets go of `commit` of the repository at `repo`, which a view held: its tree is removed when
/// no other view does.
pub fn release(repo: &Path, commit: &str, cx: &mut App) {
    if let Some(tree) = let_go(repo, commit, cx) {
        end(tree, cx);
    }
}

/// Counts a view less on `commit`'s tree. Returns the tree, no longer used, when it was the last.
fn let_go(repo: &Path, commit: &str, cx: &mut App) -> Option<HiddenTree> {
    let key = (repo.to_owned(), commit.to_owned());
    cx.update_default_global(|trees: &mut HiddenTrees, _| {
        let held = trees.held.get_mut(&key)?;
        held.views -= 1;
        (held.views == 0).then(|| trees.held.remove(&key))?
    })
    .map(|held| held.tree)
}

/// Ends the servers of `tree`, then removes it, off the UI thread.
fn end(tree: HiddenTree, cx: &mut App) {
    let stopped = crate::lsp::stop_root(tree.root(), cx);
    cx.background_spawn(async move {
        stopped.await;
        if let Err(error) = tree.remove() {
            log::warn!("{error}");
        }
    })
    .detach();
}
