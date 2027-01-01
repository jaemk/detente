//! Files of a diff of the work tree, or between two revisions, marked viewed (WORKSP-8). The marks
//! are kept by repository root and what is compared, also on disk
//! (`detente_core::saved::TreeMarks`), so opening the diff again has them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use detente_core::diff::StableHash;
use detente_core::git::Repo;
use detente_core::github::Viewed;
use detente_core::saved::{self, TreeMarks};
use gpui::{App, AppContext, Context};

use super::{DiffView, PullCopies, Stamp};

/// How long after a mark what is marked is written to disk, so many at once are written once.
const KEPT_AFTER: std::time::Duration = std::time::Duration::from_millis(300);

/// What is kept of a file marked viewed.
pub(crate) struct Seen {
    /// Of the file's text when it was marked; `None` until it is read.
    hash: Option<u64>,
    /// The file's stamp when it was last compared with `hash`.
    stamp: Stamp,
    /// Whether it had another text then.
    changed: bool,
}

/// The marks of one repository and base, shared by the views of them.
pub(crate) type Marks = Rc<RefCell<HashMap<PathBuf, Seen>>>;

#[derive(Default)]
struct LocalViewed(HashMap<(PathBuf, String), Marks>);

impl gpui::Global for LocalViewed {}

/// What was kept on disk of the diff of the work tree at `root` from `base`.
pub(super) fn kept(root: &Path, base: &str, cx: &mut App) -> TreeMarks {
    let dir = cx.default_global::<PullCopies>().0.as_ref();
    dir.and_then(|dir| saved::tree_marks(dir, root, base))
        .unwrap_or_default()
}

pub(crate) fn marks(root: &Path, base: &str, cx: &mut App) -> Marks {
    let key = (root.to_path_buf(), base.to_owned());
    if let Some(marks) = cx.default_global::<LocalViewed>().0.get(&key) {
        return marks.clone();
    }
    // Compared with the work tree when it is next read.
    let seen = |hash| Seen {
        hash: Some(hash),
        stamp: None,
        changed: false,
    };
    let kept = kept(root, base, cx).viewed.into_iter();
    let marks: Marks = Rc::new(RefCell::new(kept.map(|(p, h)| (p, seen(h))).collect()));
    let all = cx.default_global::<LocalViewed>();
    all.0.insert(key, marks.clone());
    marks
}

/// The stamp of the work tree's file at `path`, a symbolic link's own.
fn stamp_of(path: &Path) -> Stamp {
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

/// The hash of the work tree's file at `path`: of a symbolic link's target, and of nothing for
/// one that is gone.
fn hash_of(path: &Path) -> u64 {
    let text = match std::fs::read_link(path) {
        Ok(target) => Some(target.into_os_string().into_encoded_bytes()),
        Err(_) => std::fs::read(path).ok(),
    };
    let mut hash = StableHash::default();
    if let Some(text) = text {
        // An empty file is not one that is gone.
        hash.add(&[1]);
        hash.add(&text);
    }
    hash.0
}

/// A marked file to compare again: its path, and the stamp and hash kept for it.
pub(super) type Marked = (PathBuf, Stamp, u64);

/// A marked file as found: its path, the hash it was compared with, its stamp, and its hash.
pub(super) type Found = (PathBuf, u64, Stamp, u64);

/// The hashes of the files at `paths` in `rev`, by their ids; of nothing for one not there.
fn hashes_in(repo: &Repo, rev: &str, paths: &[&Path]) -> Vec<u64> {
    let names = paths.iter().map(|path| format!("{rev}:{}", path.display()));
    let ids = repo.ids(&names.collect::<Vec<_>>()).unwrap_or_default();
    let hash = |id: &Option<String>| {
        let mut hash = StableHash::default();
        if let Some(id) = id {
            hash.add(id.as_bytes());
        }
        hash.0
    };
    ids.iter().map(hash).collect()
}

/// Reads the files of `marked` in the work tree whose stamp is not the one kept, or all of them in
/// `rev`.
pub(super) fn compare(repo: &Repo, rev: Option<&str>, marked: Vec<Marked>) -> Vec<Found> {
    if let Some(rev) = rev {
        let paths: Vec<&Path> = marked.iter().map(|(path, ..)| path.as_path()).collect();
        let hashes = hashes_in(repo, rev, &paths);
        let found = marked.iter().zip(hashes);
        return (found.map(|((path, _, was), now)| (path.clone(), *was, None, now))).collect();
    }
    let root = repo.root();
    let changed = marked.into_iter().filter_map(|(path, stamp, hash)| {
        let at = root.join(&path);
        let now = stamp_of(&at);
        (now != stamp).then(|| (path, hash, now, hash_of(&at)))
    });
    changed.collect()
}

impl DiffView {
    /// Whether this is a diff of the work tree, whose viewed marks are kept here.
    pub(crate) fn local(&self) -> bool {
        self.rev.is_none()
            && self.pull.is_none()
            && self.label.is_none()
            && self.pr.opening.is_none()
    }

    pub(super) fn local_viewed(&self, path: &Path) -> Viewed {
        match self.viewed_marks.borrow().get(path) {
            None => Viewed::Unviewed,
            Some(seen) if seen.changed => Viewed::Dismissed,
            Some(_) => Viewed::Viewed,
        }
    }

    pub(super) fn set_local_viewed(
        &mut self,
        path: &Path,
        viewed: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.files.iter().any(|f| f.path == path) {
            return Err(format!("{} is not a file of the diff", path.display()));
        }
        cx.notify();
        if !viewed {
            self.viewed_marks.borrow_mut().remove(path);
            self.keep_tree_marks(cx);
            return Ok(());
        }
        let seen = Seen {
            hash: None,
            stamp: None,
            changed: false,
        };
        self.viewed_marks
            .borrow_mut()
            .insert(path.to_path_buf(), seen);
        let at = self.repo.root().join(path);
        let shown = self.shown_stamp.filter(|_| path == self.path());
        // Of all the changes, also while some of its commits show.
        let (repo, rev, of) = (self.repo.clone(), self.asked().1, path.to_path_buf());
        let read = cx.background_spawn(async move {
            if let Some(rev) = rev {
                let hash = hashes_in(&repo, &rev, &[&of]).first().copied();
                return (None, hash.unwrap_or_default(), false);
            }
            // One that changed since it was shown was not read as it is.
            let changed = shown.is_some() && super::stamp(&at) != shown;
            (stamp_of(&at), hash_of(&at), changed)
        });
        let (marks, path) = (self.viewed_marks.clone(), path.to_path_buf());
        cx.spawn(async move |this, cx| {
            let (stamp, hash, changed) = read.await;
            if let Some(seen) = marks.borrow_mut().get_mut(&path) {
                let hash = if changed { !hash } else { hash };
                (seen.hash, seen.stamp, seen.changed) = (Some(hash), stamp, changed);
            }
            let _ = this.update(cx, |this, cx| this.keep_tree_marks(cx));
        })
        .detach();
        Ok(())
    }

    /// Writes what is marked of the diff to disk in a moment, also when the view is
    /// closed by then.
    pub(super) fn keep_tree_marks(&mut self, cx: &mut Context<Self>) {
        let dir = cx.try_global::<PullCopies>().and_then(|dir| dir.0.clone());
        let Some(dir) = dir.filter(|_| self.keeps_marks()) else {
            return;
        };
        // One write takes what is marked until then.
        let (root, base) = (self.repo.root().to_path_buf(), self.marks_key());
        if self.keeping_marks.as_ref() == Some(&base) {
            return;
        }
        self.keeping_marks = Some(base.clone());
        let (viewed, read) = (self.viewed_marks.clone(), self.read_marks.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(KEPT_AFTER).await;
            let _ = this.update(cx, |this, _| this.keeping_marks = None);
            let hashed = |(path, seen): (&PathBuf, &Seen)| Some((path.clone(), seen.hash?));
            let marks = TreeMarks {
                root,
                base,
                viewed: viewed.borrow().iter().filter_map(hashed).collect(),
                read: read.borrow().clone(),
            };
            let keeping = async move { saved::keep_tree_marks(&dir, &marks) };
            // Best effort: without it they are lost when the app quits.
            if let Err(error) = cx.background_spawn(keeping).await {
                log::info!("{error}");
            }
        })
        .detach();
    }

    /// The marked files, to compare with the work tree, or the revision.
    pub(super) fn marked_viewed(&self) -> Vec<Marked> {
        if !self.keeps_marks() {
            return Vec::new();
        }
        let marks = self.viewed_marks.borrow();
        let read = marks
            .iter()
            .filter_map(|(path, seen)| Some((path.clone(), seen.stamp, seen.hash?)));
        read.collect()
    }

    /// Takes what [`compare`] found: a file with another text than it was marked with shows as
    /// changed since.
    pub(super) fn took_marked(&mut self, found: Vec<Found>, cx: &mut Context<Self>) {
        let mut marks = self.viewed_marks.borrow_mut();
        for (path, was, stamp, hash) in found {
            // Not one marked again meanwhile.
            if let Some(seen) = marks.get_mut(&path).filter(|s| s.hash == Some(was)) {
                seen.stamp = stamp;
                let changed = hash != was;
                if seen.changed != changed {
                    seen.changed = changed;
                    cx.notify();
                }
            }
        }
    }
}
