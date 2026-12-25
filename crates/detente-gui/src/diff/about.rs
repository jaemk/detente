//! A pull request's Details card (REVIEW-15), which the actions panel reads too: whether it can
//! be reverted, its branch restored, or it queued.

use detente_core::github::About;
use gpui::{App, Context, prelude::*};

use super::DiffView;
use crate::about_card::AboutCard;

impl DiffView {
    /// Reads the shown pull request's milestone, links, and what else [`AboutCard`] shows.
    pub(super) fn read_about(&mut self, cx: &mut Context<Self>) {
        let Some(pull) = self.pull.as_ref() else {
            return;
        };
        let (repository, number) = (&pull.repository, pull.number);
        let of = |card: &AboutCard| card.number == number && card.repository.same(repository);
        let card = match self.pr.about.clone().filter(|card| of(card.read(cx))) {
            Some(card) => card,
            None => {
                let card = cx.new(|_| AboutCard::new(repository.clone(), number));
                // The actions panel shows what it reads.
                cx.observe(&card, |_, _, cx| cx.notify()).detach();
                self.pr.about = Some(card.clone());
                card
            }
        };
        card.update(cx, |card, cx| card.read(cx));
    }

    /// What was read of the shown pull request, once it was.
    pub(super) fn about_pull<'a>(&self, cx: &'a App) -> Option<&'a About> {
        self.pr.about.as_ref()?.read(cx).about.as_ref()
    }

    /// Whether its base is merged into through a queue, which it is not in.
    pub(super) fn queues(&self, cx: &App) -> bool {
        (self.about_pull(cx)).is_some_and(|about| about.has_queue && about.queued.is_none())
    }
}
