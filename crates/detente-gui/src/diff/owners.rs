//! The code owners of a diff's files (REVIEW-3, `detente_core::owners`), as `CODEOWNERS` at its base
//! names them: that is the one GitHub goes by.

use std::sync::Arc;

use detente_core::owners::Owners;

use super::*;

#[derive(Default)]
pub(super) struct Owned {
    /// The rules, and the base they were read at.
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

    /// Finds who owns the files, off the UI thread.
    pub(super) fn find_owners(&mut self, cx: &mut Context<Self>) {
        let read = self.owned.rules.as_ref();
        let rules = read.filter(|(at, _)| *at == self.base);
        let rules = rules.map(|(_, rules)| rules.clone());
        if self.files.is_empty() || rules.as_ref().is_some_and(|rules| rules.is_empty()) {
            self.owned.of.clear();
            self.owned.finding = None;
            return;
        }
        let (repo, base) = (self.repo.clone(), self.base.clone());
        let files: Vec<PathBuf> = self.files.iter().map(|file| file.path.clone()).collect();
        let found = cx.background_spawn(async move {
            let rules = rules.unwrap_or_else(|| Arc::new(Owners::at(&repo, &base)));
            let owned = files.into_iter().filter_map(|path| {
                let owners = rules.of(&path).to_vec();
                (!owners.is_empty()).then_some((path, owners))
            });
            let owned = owned.collect();
            ((base, rules), owned)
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
