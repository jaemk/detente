//! Searching the pull requests of every repository in the For You tab, and the searches kept beside
//! its choices (REVIEW-1).

use detente_core::settings::Choice;

use super::*;

/// How much of a kept search its button says.
const KEPT_CHARS: usize = 28;

/// `text` among the searches kept in the settings, as it is there.
fn kept(text: &str, cx: &App) -> Option<String> {
    let searches = &crate::settings::settings(cx).github.searches;
    (searches.iter().find(|kept| kept.trim() == text)).cloned()
}

impl ForYou {
    /// Starts over with what `concern` says, nothing of it read yet. The box stays.
    pub(super) fn start(&mut self, concern: Concern) {
        *self = ForYou {
            concern,
            typed: self.typed.take(),
            ..ForYou::default()
        };
    }

    /// What it says when it lists nothing.
    pub(super) fn none_found(&self) -> &'static str {
        match self.concern {
            _ if !self.search.is_empty() && github::says_state(&self.search) => {
                "No pull request matches"
            }
            _ if !self.search.is_empty() => {
                "No open pull request matches. Add is:closed or is:merged for others."
            }
            Concern::Review => "No open pull request asks for your review",
            Concern::Reviewed => "You reviewed no other open pull request",
            Concern::Opened => "You have no open pull request",
            Concern::Assigned => "No open pull request is assigned to you",
            Concern::Mentioned => "No open pull request mentions you",
        }
    }

    /// GitHub's page of what it lists.
    pub(super) fn page(&self) -> String {
        match self.search.is_empty() {
            true => self.concern.page(&self.host),
            false => github::across_page(&self.search, &self.host),
        }
    }
}

impl PullList {
    /// The search of every repository's pull requests that shows.
    pub(crate) fn across(&self) -> Option<&str> {
        let search = Some(self.for_you.search.as_str()).filter(|search| !search.is_empty());
        search.filter(|_| self.tab == ListTab::ForYou && self.listing())
    }
}

impl Workspace {
    /// The box of a search of every repository.
    pub(super) fn search_box(window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search every repository, e.g. org:acme")
        });
        let searches = |this: &Self| {
            let list = this.pull_list.as_ref();
            list.is_some_and(|list| list.across().is_some())
        };
        cx.subscribe_in(
            &input,
            window,
            move |this, input, event, _, cx| match event {
                InputEvent::Change => {
                    let text = input.read(cx).value();
                    this.search_everywhere(&text, SEARCH_DELAY, cx);
                }
                // At once, and again after an error.
                InputEvent::PressEnter { .. } if searches(this) => this.read_for_you(false, cx),
                _ => {}
            },
        )
        .detach();
        input
    }

    /// Lists the pull requests of every repository that match `text` in the For You tab, once no
    /// other text came for `pause`; blank, those of its choice again.
    fn search_everywhere(
        &mut self,
        text: &str,
        pause: std::time::Duration,
        cx: &mut Context<Self>,
    ) {
        let text = text.trim();
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        let for_you = &mut list.for_you;
        if for_you.search == text {
            return;
        }
        list.inbox.shown = false;
        list.cursor = None;
        for_you.search = text.to_owned();
        for_you.unfound = None;
        for_you.error = None;
        if text.is_empty() {
            // What the search found is not of the choice.
            for_you.requests.clear();
            return self.read_for_you(false, cx);
        }
        let id = next_read();
        for_you.id = id;
        for_you.loading = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(pause).await;
            let _ = this.update(cx, |this, cx| {
                if this.pull_list.as_ref().is_some_and(|l| l.for_you.id == id) {
                    this.read_for_you(false, cx);
                }
            });
        })
        .detach();
    }

    /// Lists what the kept search `text` finds, the box saying it.
    fn show_kept(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.type_search(text, window, cx);
        self.search_everywhere(text, std::time::Duration::ZERO, cx);
    }

    /// Has the box of the For You tab say `text`.
    pub(super) fn type_search(&self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self
            .pull_list
            .as_ref()
            .and_then(|l| l.for_you.typed.clone());
        if let Some(typed) = typed {
            typed.update(cx, |typed, cx| typed.set_value(text.to_owned(), window, cx));
        }
    }

    /// Keeps the search shown in the settings file, or takes it out of there.
    pub fn keep_search(&mut self, cx: &mut Context<Self>) {
        let Some(search) = self.pull_list.as_ref().and_then(PullList::across) else {
            return;
        };
        let choice = match kept(search, cx) {
            Some(kept) => Choice::DropSearch(kept),
            None => Choice::KeepSearch(search.to_owned()),
        };
        if let Err(error) = crate::settings::choose(&choice, cx) {
            self.tell(error, cx);
        }
    }

    /// The box, with a star that keeps what it says.
    pub(super) fn draw_search(&self, list: &PullList, cx: &Context<Self>) -> Option<AnyElement> {
        let typed = list.for_you.typed.as_ref()?;
        let star = list.across().map(|search| {
            let (icon, tooltip) = match kept(search, cx) {
                Some(_) => (IconName::StarFill, "Stop keeping this search"),
                None => (IconName::Star, "Keep this search beside the choices"),
            };
            Button::new("keep-search")
                .debug_selector(|| "keep-search".into())
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip(tooltip)
                .on_click(cx.listener(|this, _, _, cx| this.keep_search(cx)))
        });
        let muted = cx.theme().muted_foreground;
        let input = Input::new(typed)
            .small()
            .cleanable(true)
            .prefix(Icon::from(IconName::Search).xsmall().text_color(muted))
            .map(|input| match star {
                Some(star) => input.suffix(star),
                None => input,
            });
        let input = div()
            .debug_selector(|| "for-you-typed".into())
            .key_context(crate::PULL_SEARCH_CONTEXT)
            .child(input);
        Some(input.into_any_element())
    }

    /// The buttons of the searches kept.
    pub(super) fn draw_kept(&self, list: &PullList, cx: &Context<Self>) -> Vec<Button> {
        let shown = list.across();
        let searches = crate::settings::settings(cx).github.searches;
        (searches.into_iter().enumerate())
            .map(|(at, search)| {
                Button::new(("kept-search", at))
                    .debug_selector(move || format!("kept-search-{at}"))
                    .xsmall()
                    .map(|b| match shown == Some(search.trim()) {
                        true => b.secondary().border_1().selected(true),
                        false => b.outline(),
                    })
                    .icon(IconName::Search)
                    .label(crate::truncate(&search, KEPT_CHARS))
                    .tooltip(format!("Search every repository for {search}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.show_kept(&search, window, cx);
                    }))
            })
            .collect()
    }
}
