//! Going from one pull request that asks for the user's review to the next, then to those pushed to
//! since their review (REVIEW-1): through those of the For You tab while it shows, else those of the
//! listed repository.

use super::*;
use crate::diff::ReviewSent;

/// How often a list being read is looked at, to go on once it is here.
const LISTED: std::time::Duration = std::time::Duration::from_millis(100);

/// A pull request to review.
struct Asking {
    pull: Numbered,
    title: String,
    branches: Option<github::Branches>,
    /// Whether it asks for no review, but was pushed to since the user's.
    pushed: bool,
    /// Of any repository, as For You lists it; none for the listed repository's.
    item: Option<Item>,
}

impl Asking {
    fn across((repository, item): &(Repository, Item), pushed: bool) -> Asking {
        Asking {
            pull: (repository.clone(), item.number),
            title: item.title.clone(),
            branches: item.branches.clone(),
            pushed,
            item: Some(item.clone()),
        }
    }

    fn listed(repository: &Repository, listed: &PullSummary, pushed: bool) -> Asking {
        Asking {
            pull: (repository.clone(), listed.number),
            title: listed.title.clone(),
            branches: listed.branches.clone(),
            pushed,
            item: None,
        }
    }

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
    /// How many ask for review.
    pub left: usize,
    /// How many ask for none, but were pushed to since the user's.
    pub pushed: usize,
}

impl NextUp {
    /// Which it is, and how many there are: `#7 Fix it (2 ask for your review)`.
    pub fn text(&self) -> String {
        let asking = match (self.left, self.pushed) {
            (0, _) => None,
            (1, 0) => Some("the last that asks for your review".to_owned()),
            (1, _) => Some("1 asks for your review".to_owned()),
            (left, _) => Some(format!("{left} ask for your review")),
        };
        let pushed = (self.pushed > 0).then(|| match self.left {
            0 => format!("{} pushed since your review", self.pushed),
            _ => format!("{} pushed since it", self.pushed),
        });
        let more: Vec<String> = asking.into_iter().chain(pushed).collect();
        format!("#{} {} ({})", self.number, self.title, more.join(", "))
    }
}

/// `listed` in its order but for those of a stack, the lowest of which is first: what is on it is
/// read more easily after it.
fn lowest_first(listed: Vec<Asking>) -> impl Iterator<Item = Asking> {
    let on = |at: usize| {
        let of: &Asking = &listed[at];
        (listed.iter()).position(|a| of.on(&a.pull.0, a.branches.as_ref()))
    };
    let order = github::stack_order(listed.len(), on, false);
    let mut listed: Vec<Option<Asking>> = listed.into_iter().map(Some).collect();
    order.into_iter().filter_map(move |at| listed[at].take())
}

impl ForYou {
    /// The pull requests that ask for the user's review, and those they reviewed, while it lists
    /// either.
    fn reviews(&self) -> Option<[&Vec<(Repository, Item)>; 2]> {
        match self.concern {
            _ if !self.search.is_empty() => None,
            Concern::Review => Some([&self.requests, &self.beside]),
            Concern::Reviewed => Some([&self.beside, &self.requests]),
            _ => None,
        }
    }

    /// Takes pull request `sent`, whose review was just sent, out of those that ask for one, and
    /// its mark off that it was pushed to since.
    fn review_sent(&mut self, sent: &Numbered) {
        let is = |(repository, item): &(Repository, Item)| {
            item.number == sent.1 && repository.same(&sent.0)
        };
        let listed = self.requests.len();
        let (requested, reviewed) = match self.concern {
            _ if !self.search.is_empty() => return,
            Concern::Review => (&mut self.requests, &mut self.beside),
            Concern::Reviewed => (&mut self.beside, &mut self.requests),
            _ => return,
        };
        requested.retain(|request| !is(request));
        for (_, item) in reviewed.iter_mut().filter(|request| is(request)) {
            item.pushed = false;
        }
        self.total -= (listed - self.requests.len()) as u64;
    }
}

impl PullList {
    /// What the For You tab lists to review, while it shows that.
    fn requests(&self) -> Option<[&Vec<(Repository, Item)>; 2]> {
        let shows = self.tab == ListTab::ForYou && !self.inbox.shown;
        self.for_you.reviews().filter(|_| shows)
    }

    /// The pull requests asking for the user's review, then those pushed to since their review.
    fn asking(&self) -> Vec<Asking> {
        let [requested, pushed]: [Vec<Asking>; 2] = match (self.requests(), &self.repository) {
            (Some([requested, reviewed]), _) => {
                let pushed = reviewed.iter().filter(|(_, item)| item.pushed);
                [
                    requested.iter().map(|r| Asking::across(r, false)).collect(),
                    pushed.map(|r| Asking::across(r, true)).collect(),
                ]
            }
            (None, Some(repository)) => {
                let listed = |pulls: &[PullSummary], pushed: bool| {
                    let pulls = pulls.iter();
                    pulls
                        .map(|p| Asking::listed(repository, p, pushed))
                        .collect()
                };
                [
                    listed(&self.lists.review_requested, false),
                    listed(&self.lists.pushed, true),
                ]
            }
            (None, None) => return Vec::new(),
        };
        lowest_first(requested)
            .chain(lowest_first(pushed))
            .collect()
    }

    /// Whether what would list them is being read, and nothing is known of it yet.
    fn asking_unread(&self) -> bool {
        let lists = &self.lists;
        match self.requests() {
            Some(known) => self.for_you.loading && known.iter().all(|pulls| pulls.is_empty()),
            None => self.loading && lists.review_requested.is_empty() && lists.pushed.is_empty(),
        }
    }
}

fn same(a: &Numbered, b: &Numbered) -> bool {
    a.1 == b.1 && a.0.same(&b.0)
}

impl Workspace {
    /// The pull requests to review ([`PullList::asking`]) but `shown`, from the one after it, around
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

    /// Opens the next pull request that asks for the user's review or was pushed to since it,
    /// listing them first when they are not.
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
        let (repository, number) = next.pull;
        match next.item {
            Some(item) => self.open_across(repository, item, window, cx),
            None => {
                let result = self.open_listed(number, window, cx);
                self.list_failed(result, cx);
            }
        }
    }

    /// Takes the pull request of `diff`, whose review was just sent, out of those to review, and
    /// has the view offer the next.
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
        list.for_you.review_sent(&shown);
        if (list.repository.as_ref()).is_some_and(|listed| listed.same(&shown.0)) {
            let mut lists = list.lists.clone();
            lists.review_requested.retain(|p| p.number != shown.1);
            lists.pushed.retain(|p| p.number != shown.1);
            list.take(lists);
        }
        let asking = self.asking_after(Some(&shown));
        let pushed = asking.iter().filter(|a| a.pushed).count();
        let next = asking.first().map(|next| NextUp {
            number: next.pull.1,
            title: next.title.clone(),
            left: asking.len() - pushed,
            pushed,
        });
        diff.update(cx, |diff, cx| {
            diff.pr.next_review = next;
            cx.notify();
        });
        cx.notify();
    }
}
