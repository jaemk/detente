//! The diff of the file after the shown one, computed while that is read, so that going on to it
//! waits for nothing (WORKSP-8).

use super::*;

/// What a diff is computed from.
#[derive(Clone, PartialEq)]
struct Of {
    path: PathBuf,
    from: Option<PathBuf>,
    base: String,
    rev: Option<String>,
    how: Compute,
    /// The work tree's file, when it is one side.
    stamp: Stamp,
}

pub(super) struct Ahead {
    of: Of,
    computed: Option<Result<Option<Prepared>, String>>,
    /// Computes it, unless another file is shown first.
    _computing: Task<()>,
}

impl DiffView {
    fn of(&self, index: usize) -> Option<Of> {
        let file = self.files.get(index)?;
        let work = || stamp(&self.repo.root().join(&file.path));
        Some(Of {
            path: file.path.clone(),
            from: file.from.clone(),
            base: self.base.clone(),
            rev: self.rev.clone(),
            how: self.compute_for(file),
            stamp: self.rev.is_none().then(work).flatten(),
        })
    }

    /// Computes the diff of the listed file after the shown one, off the UI thread. In one scroll
    /// of all files, those coming into view are computed there.
    pub(super) fn compute_ahead(&mut self, cx: &mut Context<Self>) {
        self.ahead = None;
        if self.all.is_some() {
            return;
        }
        let next = self.listed(cx).into_iter().find(|&i| i > self.selected);
        let next = next.filter(|&i| !self.folds_unseen(&self.files[i]));
        let Some(of) = next.and_then(|index| self.of(index)) else {
            return;
        };
        let (repo, wanted) = (self.repo.clone(), of.clone());
        let computing = cx.background_spawn(async move {
            let (from, rev) = (wanted.from.as_deref(), wanted.rev.as_deref());
            compute_prepared(&repo, &wanted.path, from, &wanted.base, rev, wanted.how)
        });
        let _computing = cx.spawn(async move |this, cx| {
            let computed = computing.await;
            let _ = this.update(cx, |this, _| {
                if let Some(ahead) = &mut this.ahead {
                    ahead.computed = Some(computed);
                }
            });
        });
        self.ahead = Some(Ahead {
            of,
            computed: None,
            _computing,
        });
    }

    /// The diff of file `index`, when it was computed ahead and nothing changed since.
    pub(super) fn take_ahead(&mut self, index: usize) -> Option<Result<Option<Prepared>, String>> {
        let of = self.of(index)?;
        let ahead = self.ahead.take_if(|ahead| ahead.of == of)?;
        ahead.computed
    }

    /// The path of the file whose diff is ready to be gone on to.
    pub fn ready_ahead(&self) -> Option<&Path> {
        let ahead = self.ahead.as_ref()?;
        ahead.computed.as_ref().map(|_| ahead.of.path.as_path())
    }
}
