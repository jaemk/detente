//! The code owners of a diff's files (REVIEW-3, `detente_core::owners`), as `CODEOWNERS` at its base
//! names them, or at the pull request's base, whatever part of it the diff shows: that is the one
//! GitHub goes by.

use std::sync::Arc;

use detente_core::owners::Owners;

use super::*;

#[derive(Default)]
pub(super) struct Owned {
    /// The rules, and the commit they were read at.
    rules: Option<(String, Arc<Owners>)>,
    /// The owners of each file that has some.
    of: HashMap<PathBuf, Vec<String>>,
    finding: Option<Task<()>>,
}

impl Owned {
    /// Whether any of the files has an owner.
    pub(super) fn any(&self) -> bool {
        !self.of.is_empty()
    }
}

impl DiffView {
    /// The code owners of file `path` of the diff, as `CODEOWNERS` writes them. None until they are
    /// found.
    pub fn owners_of(&self, path: &Path) -> &[String] {
        self.owned.of.get(path).map_or(&[], Vec::as_slice)
    }

    /// Finds the owners again when the diff's base names another commit since: `HEAD` does once
    /// another branch is checked out, also with the same changes in the work tree.
    pub(super) fn follow_owners(&self, cx: &mut Context<Self>) {
        let Some((read, _)) = &self.owned.rules else {
            return;
        };
        let (repo, base, read) = (self.repo.clone(), self.base.clone(), read.clone());
        let moved = cx.background_spawn(async move {
            let at = repo.commit_hash(&base);
            at.is_ok_and(|at| at != read)
        });
        cx.spawn(async move |this, cx| {
            if moved.await {
                let _ = this.update(cx, |this, cx| this.find_owners(cx));
            }
        })
        .detach();
    }

    /// Finds who owns the files, off the UI thread.
    pub(super) fn find_owners(&mut self, cx: &mut Context<Self>) {
        if self.files.is_empty() {
            self.owned.of.clear();
            self.owned.finding = None;
            return;
        }
        // Limited to some of its commits, the diff has another base than the pull request.
        let base = (self.pull.as_ref()).map_or(&self.base, |pull| &pull.base_oid);
        let (repo, base, read) = (self.repo.clone(), base.clone(), self.owned.rules.clone());
        let files: Vec<PathBuf> = self.files.iter().map(|file| file.path.clone()).collect();
        let found = cx.background_spawn(async move {
            // `HEAD` and a branch name another commit once one is made.
            let at = repo.commit_hash(&base).unwrap_or(base);
            let rules = match read {
                Some((of, rules)) if of == at => rules,
                _ => Arc::new(Owners::at(&repo, &at)),
            };
            let owned = files.into_iter().filter_map(|path| {
                let owners = rules.of(&path).to_vec();
                (!owners.is_empty()).then_some((path, owners))
            });
            let owned = owned.collect();
            ((at, rules), owned)
        });
        self.owned.finding = Some(cx.spawn(async move |this, cx| {
            let (rules, owned) = found.await;
            let _ = this.update(cx, |this, cx| {
                this.owned.rules = Some(rules);
                if this.owned.of != owned {
                    this.owned.of = owned;
                    cx.notify();
                }
            });
        }));
    }
}
