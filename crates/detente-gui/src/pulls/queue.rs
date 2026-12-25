//! Going from one pull request that asks for the user's review to the next (REVIEW-1): through
//! those of the For You tab while it shows, else those of the listed repository.

use super::*;
use crate::diff::ReviewSent;

/// How often a list being read is looked at, to go on once it is here.
const LISTED: std::time::Duration = std::time::Duration::from_millis(100);

/// A pull request that asks for the user's review.
struct Asking {
    pull: Numbered,
    title: String,
    branches: Option<github::Branches>,
    row: Listed,
}

impl Asking {
    /// Whether it is stacked on the one of `branches`, of `repository`.
    fn on(&self, repository: &Repository, branches: Option<&github::Branches>) -> bool {
        let both = self.branches.as_ref().zip(branches);
        both.is_some_and(|(own, other)| own.on(other)) && self.pull.0.same(repository)
    }
}

/// The pull request to review after the one shown, as its button says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextUp {
    pub number: u64,
    pub title: String,
    /// How many ask for review, with it.
    pub left: usize,
}

impl PullList {
    /// Whether the For You tab shows, listing what asks for the user's review.
    fn lists_requests(&self) -> bool {
        self.tab == ListTab::ForYou && !self.inbox.shown && self.for_you.concern == Concern::Review
    }

    /// The pull requests asking for the user's review, in the list's order but for those of a
    /// stack, the lowest of which is first: what is on it is read more easily after it.
    fn asking(&self) -> Vec<Asking> {
        let listed = self.asking_as_listed();
        let on = |at: usize| {
            let of: &Asking = &listed[at];
            (listed.iter()).position(|a| of.on(&a.pull.0, a.branches.as_ref()))
        };
        let order = github::stack_order(listed.len(), on, false);
        let mut listed: Vec<Option<Asking>> = listed.into_iter().map(Some).collect();
        order
            .into_iter()
            .filter_map(|at| listed[at].take())
            .collect()
    }

    fn asking_as_listed(&self) -> Vec<Asking> {
        if self.lists_requests() {
            let requests = self.for_you.requests.iter().enumerate();
            return requests
                .map(|(at, (repository, item))| Asking {
                    pull: (repository.clone(), item.number),
                    title: item.title.clone(),
                    branches: item.branches.clone(),
                    row: Listed::Request(at),
                })
                .collect();
        }
        let Some(repository) = &self.repository else {
            return Vec::new();
        };
        (self.lists.review_requested.iter())
            .map(|listed| Asking {
                pull: (repository.clone(), listed.number),
                title: listed.title.clone(),
                branches: listed.branches.clone(),
                row: Listed::Pull(listed.number),
            })
            .collect()
    }

    /// Whether what would list them is being read, and nothing is known of it yet.
    fn asking_unread(&self) -> bool {
        match self.lists_requests() {
            true => self.for_you.loading && self.for_you.requests.is_empty(),
            false => self.loading && self.lists.review_requested.is_empty(),
        }
    }
}

fn same(a: &Numbered, b: &Numbered) -> bool {
    a.1 == b.1 && a.0.same(&b.0)
}

impl Workspace {
    /// The pull requests asking for the user's review but `shown`, from the one after it, around
    /// the list's end. One reviewed is no longer listed: from where it was.
    fn asking_after(&self, shown: Option<&Numbered>) -> Vec<Asking> {
        let Some(list) = &self.pull_list else {
            return Vec::new();
        };
        let mut asking = list.asking();
        let at = shown.and_then(|shown| asking.iter().position(|a| same(&a.pull, shown)));
        let (from, branches) = match at {
            Some(at) => (at, asking.remove(at).branches),
            None => list.reviewed.clone(),
        };
        if !asking.is_empty() {
            let from = from % asking.len();
            asking.rotate_left(from);
        }
        // What was on one reviewed is on none listed now, but still next.
        let above = shown.and_then(|(repository, _)| {
            (asking.iter()).position(|a| a.on(repository, branches.as_ref()))
        });
        asking.rotate_left(above.unwrap_or(0));
        asking
    }

    /// Opens the next pull request that asks for the user's review, listing them first when they
    /// are not.
    pub fn next_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pull_list.is_none()
            && let Err(error) = self.list_pulls(cx)
        {
            return self.tell(error, cx);
        }
        if !self.pull_list.as_ref().is_some_and(PullList::asking_unread) {
            return self.open_next_review(window, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(LISTED).await;
                let listed = this.update_in(cx, |this, window, cx| {
                    let reading = |list: &PullList| list.asking_unread();
                    let listed = !this.pull_list.as_ref().is_some_and(reading);
                    if listed {
                        this.open_next_review(window, cx);
                    }
                    listed
                });
                // Opened, or the window is gone.
                if listed.unwrap_or(true) {
                    return;
                }
            }
        })
        .detach();
    }

    fn open_next_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.pulls_in_tabs(cx).1;
        let Some(next) = self.asking_after(shown.as_ref()).into_iter().next() else {
            // A list that could not be read says why itself.
            if self.pull_list.as_ref().is_some_and(|l| l.error.is_none()) {
                self.tell("no other pull request asks for your review", cx);
            }
            return;
        };
        match next.row {
            Listed::Request(at) => self.open_request(at, window, cx),
            _ => {
                let result = self.open_listed(next.pull.1, window, cx);
                self.list_failed(result, cx);
            }
        }
    }

    /// Takes the pull request of `diff`, whose review was just sent, out of those asking for one,
    /// and has the view offer the next.
    pub(crate) fn review_sent(
        &mut self,
        diff: &Entity<crate::diff::DiffView>,
        _: &ReviewSent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = (diff.read(cx).pull.as_ref()).map(|p| (p.repository.clone(), p.number));
        let (Some(shown), Some(list)) = (shown, self.pull_list.as_mut()) else {
            return;
        };
        let mut asking = list.asking();
        let Some(at) = asking.iter().position(|a| same(&a.pull, &shown)) else {
            return;
        };
        list.reviewed = (at, asking.swap_remove(at).branches);
        if list.for_you.concern == Concern::Review {
            let requests = &mut list.for_you.requests;
            let requested = requests.len();
            requests.retain(|(repository, item)| !same(&(repository.clone(), item.number), &shown));
            list.for_you.total -= (requested - requests.len()) as u64;
        }
        if (list.repository.as_ref()).is_some_and(|listed| listed.same(&shown.0)) {
            let mut lists = list.lists.clone();
            lists.review_requested.retain(|p| p.number != shown.1);
            list.take(lists);
        }
        let asking = self.asking_after(Some(&shown));
        let next = asking.first().map(|next| NextUp {
            number: next.pull.1,
            title: next.title.clone(),
            left: asking.len(),
        });
        diff.update(cx, |diff, cx| {
            diff.pr.next_review = next;
            cx.notify();
        });
        cx.notify();
    }
}
