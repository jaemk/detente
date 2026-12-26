//! Taking a stash that conflicts back out of the work tree (GITOPS-7): how the files it changed
//! were is kept when it is applied.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::git::{Error, Repo};
use crate::staging::ended_by_nul;

/// A stash that was applied and conflicts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StashApplied {
    /// Its commit.
    pub oid: String,
    /// The commit it was applied on, and the tree of the index then.
    head: String,
    index: String,
    /// The tracked files it changed, or conflicts in.
    files: BTreeSet<String>,
}

/// What `git stash apply` came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Laid {
    /// The changes are there again.
    Clean,
    /// They are, and git resolved what conflicts as it was before (`rerere.autoupdate`).
    Resolved,
    /// Some conflict.
    Conflicts,
}

/// Where it is kept, in the directory of the work tree's index.
const KEPT: &str = "detente/stash-applied";

fn text(out: Vec<u8>) -> String {
    String::from_utf8_lossy(&out).trim_end().to_owned()
}

fn names(out: Vec<u8>) -> BTreeSet<String> {
    let out = String::from_utf8_lossy(&out);
    out.split_terminator('\0').map(str::to_owned).collect()
}

impl Repo {
    /// Runs `git stash apply` with `args` for `oid`, all or a part of stash `of`. When it conflicts,
    /// how the files were is kept, for [`Self::take_stash_out`].
    pub(crate) fn apply_keeping(&self, args: &[&str], oid: &str, of: &str) -> Result<Laid, Error> {
        let index = self.git(&["write-tree"]).map(text);
        match self.git(&[&["stash", "apply", "--quiet"], args, &[oid]].concat()) {
            Ok(_) => Ok(Laid::Clean),
            Err(error) if !self.has_unmerged() => {
                if error.resolved_as_before() {
                    return Ok(Laid::Resolved);
                }
                // git leaves the untracked files it brought, which would be in the way of a retry.
                let _ = self.delete_untracked_of(oid);
                Err(error)
            }
            Err(_) => {
                if let (Ok(index), Some(head)) = (index, self.head_id()) {
                    // Without it, what conflicts is still there to resolve.
                    let _ = self.keep_applied(of, head, index);
                }
                Ok(Laid::Conflicts)
            }
        }
    }

    fn keep_applied(&self, oid: &str, head: String, index: String) -> Result<(), Error> {
        let changed = ["diff", "--cached", "--name-only", "--no-renames", "-z"];
        let files = names(self.git(&[&changed[..], &[&index]].concat())?);
        let kept = [oid.to_owned(), head, index].into_iter().chain(files);
        let path = self.git_path(KEPT)?;
        let written = (path.parent())
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, kept.collect::<Vec<_>>().join("\0")));
        written.map_err(|e| Error {
            command: "stash apply".into(),
            message: e.to_string(),
        })
    }

    /// The stash whose changes are what conflicts in the work tree, when it was applied here and
    /// can be taken out: it is still there, and nothing was committed since.
    pub fn stash_applied(&self) -> Option<StashApplied> {
        let kept = std::fs::read_to_string(self.git_path(KEPT).ok()?).ok()?;
        let mut kept = kept.split('\0').map(str::to_owned);
        let applied = StashApplied {
            oid: kept.next()?,
            head: kept.next()?,
            index: kept.next()?,
            files: kept.collect(),
        };
        let of_it = |path: &PathBuf| applied.files.contains(&*path.to_string_lossy());
        let unmerged = self.unmerged().ok()?;
        let still = !unmerged.is_empty()
            && unmerged.iter().all(of_it)
            && self.operation().is_none()
            && self.head_id().as_ref() == Some(&applied.head)
            && (self.stashes().ok()?.iter()).any(|stash| stash.oid == applied.oid)
            && self.conflicts_with(&applied.oid).ok()?;
        still.then_some(applied)
    }

    /// Whether the other side of what conflicts is stash `oid`, not one applied after it: no file
    /// has another version of it than the stash, or none where the stash has it.
    fn conflicts_with(&self, oid: &str) -> Result<bool, Error> {
        let listed = self.git(&["ls-files", "--unmerged", "-z"])?;
        let mut theirs = BTreeMap::<String, Option<String>>::new();
        for entry in names(listed) {
            let Some((meta, path)) = entry.split_once('\t') else {
                continue;
            };
            let object = theirs.entry(path.to_owned()).or_default();
            if let Some(meta) = meta.strip_suffix(" 3") {
                *object = meta.split(' ').nth(1).map(str::to_owned);
            }
        }
        let args = [
            "--literal-pathspecs",
            "ls-tree",
            "-z",
            "--full-tree",
            oid,
            "--",
        ];
        let paths = theirs.keys().map(String::as_str);
        let has = names(self.git(&args.into_iter().chain(paths).collect::<Vec<_>>())?);
        // A file the stash does not have was renamed here, or deleted by it.
        Ok(has.iter().all(|entry| {
            let (meta, path) = entry.split_once('\t').unwrap_or_default();
            (theirs.get(path)).is_none_or(|object| {
                (object.as_ref()).is_some_and(|object| meta.ends_with(object.as_str()))
            })
        }))
    }

    /// Puts the files `applied` changed back as they were before it, in the index and the work
    /// tree, and deletes the untracked ones it brought unless they were changed since. The stash
    /// is kept.
    pub fn take_stash_out(&self, applied: &StashApplied) -> Result<String, String> {
        if self.stash_applied().as_ref() != Some(applied) {
            return Err("what conflicts is not the stash any more".into());
        }
        let failed = |e: Error| format!("could not take the stash out: {}", e.message.trim());
        let all = ["ls-tree", "-r", "-z", "--name-only", "--full-tree"];
        let there = names(
            self.git(&[&all[..], &[&applied.index]].concat())
                .map_err(failed)?,
        );
        let (old, new): (Vec<&str>, Vec<&str>) =
            (applied.files.iter().map(String::as_str)).partition(|path| there.contains(*path));
        let new_of = ["rm", "--quiet", "--force", "--ignore-unmatch"];
        let source = format!("--source={}", applied.index);
        let old_of = ["restore", &source, "--staged", "--worktree"];
        for (args, paths) in [(new_of, new), (old_of, old)] {
            if paths.is_empty() {
                continue;
            }
            let from = ["--pathspec-from-file=-", "--pathspec-file-nul"];
            let args = [&["--literal-pathspecs"][..], &args, &from].concat();
            let paths = ended_by_nul(paths.into_iter().map(Path::new));
            self.git_with(&args, &[], &paths).map_err(failed)?;
        }
        self.delete_untracked_of(&applied.oid).map_err(failed)?;
        if let Ok(kept) = self.git_path(KEPT) {
            let _ = std::fs::remove_file(kept);
        }
        Ok("took the stash out again: it is still in Git > Stashes...".into())
    }

    /// Deletes the untracked files stash `oid` has that are as it has them, and not in git since.
    fn delete_untracked_of(&self, oid: &str) -> Result<(), Error> {
        let untracked = format!("{oid}^3");
        if !self.has_commit(&untracked) {
            return Ok(());
        }
        let out = self.git(&["ls-tree", "-r", "-z", "--full-tree", &untracked])?;
        for entry in names(out) {
            let Some((of, path)) = entry.split_once('\t') else {
                continue;
            };
            let at = self.root().join(path);
            let file = at.symlink_metadata().is_ok_and(|meta| meta.is_file());
            let tracked = self.git(&["--literal-pathspecs", "ls-files", "-z", "--", path])?;
            if !file
                || !tracked.is_empty()
                || !of.ends_with(&text(self.git(&["hash-object", "--", path])?))
            {
                continue;
            }
            let _ = std::fs::remove_file(&at);
            // With the directories made for it: one with something in it stays.
            let above = at.ancestors().skip(1).take_while(|dir| *dir != self.root());
            above
                .map(std::fs::remove_dir)
                .take_while(Result::is_ok)
                .for_each(drop);
        }
        Ok(())
    }
}
