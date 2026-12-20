//! Files of a work tree diff marked viewed (WORKSP-8). The marks are kept for the app's run by
//! repository root and base, so closing and opening the diff keeps them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use detente_core::github::Viewed;
use gpui::{App, AppContext, Context};

use super::{DiffView, Stamp};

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

pub(crate) fn marks(root: &Path, base: &str, cx: &mut App) -> Marks {
    let all = cx.default_global::<LocalViewed>();
    let key = (root.to_path_buf(), base.to_owned());
    all.0.entry(key).or_default().clone()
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
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// A marked file to compare again: its path, and the stamp and hash kept for it.
pub(super) type Marked = (PathBuf, Stamp, u64);

/// A marked file as found: its path, the hash it was compared with, its stamp, and its hash.
pub(super) type Found = (PathBuf, u64, Stamp, u64);

/// Reads the files of `marked` in the work tree at `root` whose stamp is not the one kept.
pub(super) fn compare(root: &Path, marked: Vec<Marked>) -> Vec<Found> {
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
        let read = cx.background_spawn(async move { (stamp_of(&at), hash_of(&at)) });
        let (marks, path) = (self.viewed_marks.clone(), path.to_path_buf());
        cx.spawn(async move |_, _| {
            let (stamp, hash) = read.await;
            if let Some(seen) = marks.borrow_mut().get_mut(&path) {
                (seen.hash, seen.stamp) = (Some(hash), stamp);
            }
        })
        .detach();
        Ok(())
    }

    /// The marked files, to compare with the work tree.
    pub(super) fn marked_viewed(&self) -> Vec<Marked> {
        if !self.local() {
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
