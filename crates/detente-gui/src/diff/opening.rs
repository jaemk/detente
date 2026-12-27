//! Opening a pull request from what is known of it (REVIEW-1): its tab shows at once, then its
//! overview when GitHub answers, its files and diff once its commits are fetched, and its threads
//! and timeline, which GitHub takes longest over.

use std::time::{Duration, Instant};

use gpui::component::spinner::Spinner;

use super::*;

/// The directory copies of the pull requests read are kept in (`detente_core::saved`), an app
/// global; none are kept until the app sets it.
#[derive(Clone, Default)]
pub struct PullCopies(pub Option<PathBuf>);

impl Global for PullCopies {}

/// What a view waits for while its pull request opens.
#[derive(Debug, Clone, Copy)]
pub struct Opening {
    /// Whether the pull request is known and its commits are fetched; else it is being read
    /// from GitHub, and only what the list said of it is known.
    pub fetching: bool,
    since: Instant,
}

impl DiffView {
    /// A view of `pull`, which it reads. With `base`, `pull` is a copy from when it was shown
    /// last, diffed from there: it shows as it was, when its commits are still here, until it
    /// is read. Without, `pull` is only what a list said of it, and a copy kept on disk
    /// ([`PullCopies`]) shows first when there is one.
    pub fn for_pull(
        repo: Repo,
        pull: PullRequest,
        base: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let head = pull.head_oid.clone();
        let from = base.clone().unwrap_or_default();
        let mut view = Self::new(repo, None, from, Some(head), Vec::new(), window, cx);
        view.pr.opening = Some(Opening {
            fetching: base.is_some(),
            since: Instant::now(),
        });
        view.pr.conversation = true;
        if base.is_some() {
            record_viewed(&pull, cx);
        }
        view.set_pull(pull, window, cx);
        view.read_left(cx);
        match base {
            Some(base) => view.show_copy(base, window, cx),
            None => view.find_copy(window, cx),
        }
        view.read_again(window, cx);
        // After the refresh, which clears the notice.
        view.take_unsent(window, cx);
        view
    }

    /// Shows the copy of the pull request kept on disk, when there is one and nothing newer
    /// was read before it.
    fn find_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = cx.default_global::<PullCopies>().0.clone();
        let (Some(dir), Some(pull)) = (dir, &self.pull) else {
            return;
        };
        let (repository, number) = (pull.repository.clone(), pull.number);
        let copy = cx
            .background_spawn(async move { detente_core::saved::load(&dir, &repository, number) });
        cx.spawn_in(window, async move |this, cx| {
            let Some(copy) = copy.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(opening) = this.pr.opening.as_mut().filter(|o| !o.fetching) else {
                    return;
                };
                opening.fetching = true;
                this.rev = Some(copy.pull.head_oid.clone());
                this.set_pull(copy.pull, window, cx);
                this.show_copy(copy.base, window, cx);
            });
        })
        .detach();
    }

    /// Reads the pull request again as it is opened again, unless that would drop something
    /// the user is in the middle of.
    pub fn catch_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pull) = self.pull.as_ref().filter(|p| !p.id.is_empty()) {
            record_viewed(pull, cx);
        }
        if !self.pr.refreshing && !self.holds_refresh() {
            self.read_again(window, cx);
        }
    }

    /// Shows the diff of the copy the view opened with, from `base`, when its commits are in
    /// the work tree; else the read of the pull request fetches them.
    fn show_copy(&mut self, base: String, window: &mut Window, cx: &mut Context<Self>) {
        let (repo, head) = (self.repo.clone(), self.rev.clone());
        let from = base.clone();
        let wanted = head.clone();
        let read =
            cx.background_spawn(async move { Read::new(&repo, &from, head.as_deref(), None).ok() });
        cx.spawn_in(window, async move |this, cx| {
            let Some(read) = read.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                // Not once the pull request was read, at this head or another.
                if this.pr.opening.is_some() && this.rev == wanted {
                    this.pr.opening = None;
                    this.base = base;
                    this.show_read(read, window, cx);
                    this.count_since(cx);
                }
            });
        })
        .detach();
    }

    /// Shows the files of `read` and the diff of the first, or of the one the user was at when
    /// they left the pull request, at the line they were on.
    pub(super) fn show_read(&mut self, read: Read, window: &mut Window, cx: &mut Context<Self>) {
        self.files = read.files;
        self.files_listed(cx);
        if self.go_to_left(window, cx) {
            return;
        }
        match read.first {
            Some(first) => self.show(0, first, window, cx),
            None => self.select_later(0, false, window, cx),
        }
    }

    /// Shows `pull`, read while the view had counted `writes` writes, when the view is opening:
    /// its commits are fetched next. When only its overview was read (`partial`), what is said
    /// on it stays as the copy shown has it. Returns whether the view is opening.
    pub(super) fn read_while_opening(
        &mut self,
        pull: &PullRequest,
        partial: bool,
        writes: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let unread = self.unread();
        let Some(opening) = self.pr.opening.as_mut() else {
            return false;
        };
        opening.fetching = true;
        record_viewed(pull, cx);
        crate::account::ensure(cx);
        // A comment sent on the copy shown is not in what was read.
        if self.pr.writes.get() == writes {
            let mut pull = pull.clone();
            if let Some(copy) = self.pull.as_ref().filter(|_| partial && !unread) {
                pull.threads = copy.threads.clone();
                pull.timeline = copy.timeline.clone();
            }
            self.rev = Some(pull.head_oid.clone());
            self.pr.partial = partial;
            self.set_pull(pull, window, cx);
        }
        true
    }

    /// Shows the diff read from `base` to the head of the overview shown, while the rest of the
    /// pull request is read.
    pub(super) fn show_overview(
        &mut self,
        base: &str,
        read: Read,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pr.partial && self.pr.opening.take().is_some() {
            self.base = base.to_owned();
            self.show_read(read, window, cx);
        }
    }

    /// Draws the view each second while it opens, for the time it says.
    pub(super) fn count_opening(&mut self, cx: &mut Context<Self>) {
        let Some(opening) = self.pr.opening.as_mut() else {
            return;
        };
        opening.since = Instant::now();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let opening = this.update(cx, |this, cx| {
                    cx.notify();
                    this.pr.opening.is_some() && this.pr.refreshing
                });
                if !opening.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Whether only what a list said of the pull request is known.
    pub(super) fn unread(&self) -> bool {
        self.pr.opening.is_some_and(|opening| !opening.fetching)
    }

    /// Drawn in place of the diff while the pull request opens: what is waited for, or a
    /// button to try again when it failed (the header says why).
    pub(super) fn opening_body(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let opening = self.pr.opening?;
        let muted = cx.theme().muted_foreground;
        let body = v_flex()
            .debug_selector(|| "opening".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .justify_center()
            .gap_2()
            .text_color(muted);
        if !self.pr.refreshing {
            let page = self.pull.as_ref().map(|pull| {
                let url = pull.url.clone();
                Button::new("open-page")
                    .debug_selector(|| "open-page".into())
                    .small()
                    .ghost()
                    .label("Open on GitHub")
                    .on_click(move |_, _, cx| cx.open_url(&url))
            });
            let again = Button::new("open-again")
                .small()
                .label("Try Again")
                .on_click(cx.listener(|this, _, window, cx| {
                    let result = this.refresh_asked(window, cx);
                    this.report(result, cx);
                }));
            return Some(
                body.child("The pull request did not open.")
                    .child(h_flex().gap_2().child(again).children(page))
                    .into_any_element(),
            );
        }
        let doing = match opening.fetching {
            true => "Fetching its commits...",
            false => "Reading it from GitHub...",
        };
        let number = self.pull.as_ref().map_or(0, |pull| pull.number);
        let fetching = super::pull::fetching(number);
        let far = crate::busy::progress(&fetching, cx);
        let reading = self.pull.as_ref().map(super::pull::reading);
        let of_it: Vec<_> = [Some(fetching), reading].into_iter().flatten().collect();
        let seconds = opening.since.elapsed().as_secs();
        let seconds = (seconds > 1).then(|| format!("{seconds} s"));
        let said: Vec<String> = far.into_iter().chain(seconds).collect();
        Some(
            body.child(Spinner::new().color(muted))
                .child(doing)
                // The line is there from the start, so nothing moves when the time shows.
                .child(div().h(px(18.)).text_xs().child(said.join(", ")))
                .children(crate::busy::cancel_labelled("opening-cancel", &of_it, cx))
                .into_any_element(),
        )
    }
}

/// The changes of a pull request since the user had it open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SinceLeft {
    /// The head it was shown at then.
    pub from: String,
    /// How many files changed since.
    pub files: usize,
}

impl DiffView {
    /// Keeps where the user is in the pull request, for when it is opened again.
    pub(crate) fn note_left(&self, cx: &App) {
        let dir = cx.try_global::<PullCopies>().and_then(|dir| dir.0.as_ref());
        let shown = self.files.get(self.selected);
        // One still opening has not come to where they were.
        let (Some(dir), Some(pull), Some(file), None) = (dir, &self.pull, shown, self.pr.opening)
        else {
            return;
        };
        let (old, new) = self.cursor_lines();
        let left = detente_core::saved::Left {
            head: pull.head_oid.clone(),
            path: file.path.clone(),
            old,
            new,
        };
        // Best effort: without it the pull request opens at its first file.
        if let Err(error) = detente_core::saved::leave(dir, &pull.repository, pull.number, &left) {
            log::info!("{error}");
        }
    }

    /// Reads where the user was in the pull request when they left it.
    fn read_left(&mut self, cx: &App) {
        let dir = cx.try_global::<PullCopies>().and_then(|dir| dir.0.as_ref());
        if let (Some(dir), Some(pull)) = (dir, &self.pull) {
            self.pr.left = detente_core::saved::left(dir, &pull.repository, pull.number);
            self.pr.left_head = self.pr.left.as_ref().map(|left| left.head.clone());
        }
    }

    /// Goes to where the user was in the pull request, which this new view shows already.
    pub(crate) fn recall(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.read_left(cx);
        self.go_to_left(window, cx);
        self.count_since(cx);
        self.read_stack(cx);
        self.read_waiting_runs(cx);
        self.read_about(cx);
        self.take_unsent(window, cx);
    }

    /// Shows the file the user was at when they left, at their line: whether it is still changed.
    fn go_to_left(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(left) = self.pr.left.take() else {
            return false;
        };
        let Some(index) = self.files.iter().position(|f| f.path == left.path) else {
            return false;
        };
        self.reloading = Some((left.path, super::Place::Line(left.old, left.new)));
        self.select_later(index, false, window, cx);
        true
    }

    /// Counts, off the UI thread, the files changed since the head the user last had open and
    /// since the one they reviewed, where the one shown is another, without those only the base
    /// branch changed ([`detente_core::git::Repo::since`]).
    pub(super) fn count_since(&mut self, cx: &mut Context<Self>) {
        (self.pr.since_left, self.pr.since_review) = (None, None);
        let Some(pull) = &self.pull else {
            return;
        };
        let head = pull.head_oid.clone();
        let left = (self.pr.left_head.clone()).filter(|left| *left != head);
        let reviewed = (pull.reviewed_oid.clone())
            .filter(|reviewed| *reviewed != head && self.unready(&[reviewed.as_str()]).is_none());
        if left.is_none() && reviewed.is_none() {
            return;
        }
        let base = (self.pr.full_range.as_ref()).map_or(&self.base, |(base, _)| base);
        let (repo, base, to) = (self.repo.clone(), base.clone(), head.clone());
        let (from, since_review) = (left.clone(), reviewed.clone());
        // None when the commit is no longer here, as after its branch was pushed over.
        let counted = cx.background_spawn(async move {
            let count = |earlier: String| {
                let since = repo.since(&earlier, &base, &to).ok()?;
                Some(since.changed.len())
            };
            let same = from == since_review;
            let review = since_review.and_then(count);
            let left = match same {
                true => review,
                false => from.and_then(count),
            };
            (left, review)
        });
        cx.spawn(async move |this, cx| {
            let (files, review) = counted.await;
            let _ = this.update(cx, |this, cx| {
                let pull = this.pull.as_ref().filter(|pull| pull.head_oid == head);
                let Some(pull) = pull else {
                    return;
                };
                // Reviewed again meanwhile, that is of another commit.
                this.pr.since_review = review.filter(|_| pull.reviewed_oid == reviewed);
                this.pr.since_left = (left.zip(files.filter(|files| *files > 0)))
                    .map(|(from, files)| SinceLeft { from, files });
                cx.notify();
            });
        })
        .detach();
    }
}

/// Keeps a copy of `pull`, diffed from `base`, on disk for the next time it is opened, off the
/// UI thread.
pub(crate) fn keep_copy(pull: &PullRequest, base: &str, cx: &mut App) {
    let Some(dir) = cx.default_global::<PullCopies>().0.clone() else {
        return;
    };
    let copy = detente_core::saved::SavedPull {
        pull: pull.clone(),
        base: base.to_owned(),
    };
    // Best effort: without it the pull request is read from GitHub as the first time.
    cx.background_spawn(async move {
        if let Err(error) = detente_core::saved::save(&dir, &copy) {
            log::info!("{error}");
        }
    })
    .detach();
}

/// Lists `pull` first in the recently viewed, off the UI thread.
pub(super) fn record_viewed(pull: &PullRequest, cx: &mut App) {
    crate::pulls::note_viewed(&pull.repository, pull.number, cx);
    let Some(recent) = cx.default_global::<crate::pulls::Recent>().0.clone() else {
        return;
    };
    let pull = pull.clone();
    // Best effort: the pull request still opens when the file cannot be written.
    cx.background_spawn(async move {
        if let Err(error) = detente_core::recent::record(&recent, &pull) {
            log::info!("{error}");
        }
    })
    .detach();
}
