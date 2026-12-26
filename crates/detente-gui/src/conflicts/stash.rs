//! Taking a stash whose changes conflict back out of the files (GITOPS-7).

use gpui::{AppContext, Context};

use super::{Asked, ConflictView, watch};

impl ConflictView {
    /// Puts the files the stash changed back as they were before it was applied, once asked
    /// twice in a row. The stash is kept. Git runs off the UI thread.
    pub fn take_stash_out(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.editing.is_some() {
            self.status = format!("finish editing the result first: {}", self.edit_keys(cx));
            return;
        }
        let (Some(repo), Some(stash)) = (self.repo.clone(), self.stash.clone()) else {
            self.status = "what conflicts is not a stash that was applied here".into();
            return;
        };
        if self.confirming != Some(Asked::TakeStashOut) {
            self.confirming = Some(Asked::TakeStashOut);
            let what = "take the stash out of the files again? what you did to them since is lost";
            self.status = format!("{what}, the stash is kept");
            return;
        }
        self.confirming = None;
        self.busy = true;
        self.status = "taking the stash out...".into();
        let taking = cx.background_spawn(async move {
            let done = repo.take_stash_out(&stash);
            (done, watch::Reading::of(&repo, &[]))
        });
        cx.spawn(async move |this, cx| {
            let (done, now) = taking.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                if this.take_in(now).is_some() {
                    this.status = done.unwrap_or_else(|error| error);
                }
                cx.notify();
            });
        })
        .detach();
    }
}
