//! Committing the changes suggested in review comments to the pull request's branch, one or
//! several together (REVIEW-4).

use detente_core::github::{NewCommit, Replaced, apply_suggestions};
use detente_core::outbox;

use super::*;

impl DiffView {
    /// The suggested change in comment `comment` of thread `index`, when it can be committed:
    /// the thread is on the new lines only (not starting on removed ones), current, and not
    /// resolved.
    pub fn suggestion(&self, index: usize, comment: usize) -> Option<String> {
        let pull = self.pull.as_ref()?;
        let thread = pull.threads.get(index)?;
        let waits = outbox::waiting_id(&thread.comments.get(comment)?.id);
        if waits.is_some() || !review::takes_suggestion(pull.state, thread) {
            return None;
        }
        github::suggestion(&thread.comments.get(comment)?.body)
    }

    /// The suggestions chosen to be committed together that still can be, each as its thread and
    /// its comment's place in it.
    pub fn chosen_suggestions(&self) -> Vec<(usize, usize)> {
        let threads = self.pull.as_ref().map_or(&[][..], |pull| &pull.threads);
        let place = |id: &String| {
            threads.iter().enumerate().find_map(|(i, thread)| {
                let j = thread.comments.iter().position(|c| c.id == *id)?;
                Some((i, j))
            })
        };
        (self.pr.chosen.iter())
            .filter(|id| !self.pr.committed.contains_key(*id))
            .filter_map(place)
            .filter(|(i, j)| self.suggestion(*i, *j).is_some())
            .collect()
    }

    /// Adds the suggestion in comment `comment` of thread `index` to those to commit together,
    /// or takes it out of them.
    pub fn choose_suggestion(
        &mut self,
        index: usize,
        comment: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        (self.suggestion(index, comment))
            .ok_or("the comment has no suggestion that can be committed")?;
        let threads = self.pull.as_ref().map_or(&[][..], |pull| &pull.threads);
        let id = threads[index].comments[comment].id.clone();
        match self.pr.chosen.iter().position(|chosen| *chosen == id) {
            Some(at) => drop(self.pr.chosen.remove(at)),
            None => self.pr.chosen.push(id),
        }
        cx.notify();
        Ok(())
    }

    /// Commits the suggestions chosen, as one commit.
    pub fn commit_chosen(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let chosen = self.chosen_suggestions();
        if chosen.is_empty() {
            return Err("no suggestion is chosen".into());
        }
        self.commit_suggestions(&chosen, window, cx)
    }

    /// Commits the suggested change in comment `comment` of thread `index`
    /// ([`Self::commit_suggestions`]).
    pub fn commit_suggestion(
        &mut self,
        index: usize,
        comment: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.commit_suggestions(&[(index, comment)], window, cx)
    }

    /// Commits the suggested changes of `places`, each a thread and its comment's place in it,
    /// to the pull request's head branch on GitHub as one commit (REVIEW-4), which names who
    /// suggested them. The files are read at the head shown here and the commit expects that
    /// head, so it fails if the branch has moved since, as it does when a comment no longer says
    /// what is shown. Once GitHub has it, the pull request is
    /// read again (or, while something holds that, once it ends) and the notice names the
    /// commit; when GitHub refuses, the error is shown. Refused while another is being sent or
    /// has not been read.
    fn commit_suggestions(
        &mut self,
        places: &[(usize, usize)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let pull = self.pull.as_ref().ok_or("not a pull request")?;
        // A commit to a merged or closed one's branch would not reach its base.
        match pull.state {
            PullState::Open => {}
            PullState::Merged => return Err("the pull request is merged".into()),
            PullState::Closed => return Err("the pull request is closed".into()),
        }
        // The files with what is replaced in them, the comments, and who wrote them.
        let mut files: Vec<(String, Vec<Replaced>)> = Vec::new();
        let (mut ids, mut said_then, mut authors) = (Vec::new(), Vec::new(), Vec::new());
        let me = pull.viewer.as_ref().map(|me| me.login.as_str());
        for &(index, comment) in places {
            let thread =
                (pull.threads.get(index)).ok_or_else(|| format!("no review thread {index}"))?;
            let said = (thread.comments.get(comment))
                .ok_or_else(|| format!("no comment {comment} in the thread"))?;
            let with = (self.suggestion(index, comment))
                .ok_or("the comment has no suggestion that can be committed")?;
            ids.push(said.id.clone());
            said_then.push((said.id.clone(), said.body.clone()));
            let author = said.author.as_deref().map(crate::chrome::login);
            if let Some(author) = author.filter(|author| Some(*author) != me)
                && !authors.iter().any(|listed| listed == author)
            {
                authors.push(author.to_owned());
            }
            let end = thread.line.unwrap_or_default();
            let start = thread.start_on_side().unwrap_or(end);
            let replaced = Replaced { start, end, with };
            match files.iter_mut().find(|(path, _)| *path == thread.path) {
                Some((_, listed)) => listed.push(replaced),
                None => files.push((thread.path.clone(), vec![replaced])),
            }
        }
        // The next is made on the head this one leaves, which has to be read first.
        if self.pr.committed.values().any(Option::is_none) {
            return Err("a suggestion is being committed".into());
        }
        if !self.pr.committed.is_empty() && self.pr.refreshing {
            return Err("the pull request is being read".into());
        }
        if !self.pr.committed.is_empty() && self.pr.held {
            return Err("the last commit has not been read: Refresh reads it".into());
        }
        if ids.iter().any(|id| self.pr.committed.contains_key(id)) {
            return Err("the suggestion was committed".into());
        }
        let repository =
            (pull.head_repository.clone()).ok_or("the pull request's head repository is gone")?;
        let repo = self.repo.clone();
        let (branch, head) = (pull.head_ref.clone(), pull.head_oid.clone());
        let one = ids.len() == 1;
        let (what, headline, doing) = match one {
            true => (
                "the suggestion".to_owned(),
                "Apply suggestion from code review",
                "Committing suggestion...",
            ),
            false => (
                format!("{} suggestions", ids.len()),
                "Apply suggestions from code review",
                "Committing suggestions...",
            ),
        };
        for id in &ids {
            self.pr.committed.insert(id.clone(), None);
        }
        self.pr.sync_error = None;
        self.notice = None;
        cx.notify();
        let (connect, writing) = writer(&self.pr.writes, self.host(), cx);
        let failed = format!("could not commit {what}");
        let may = format!("{what} may have been committed");
        let sent = crate::busy::spawn(doing, cx, async move {
            let mut changed = Vec::with_capacity(files.len());
            for (path, replaced) in files {
                let text = (repo.read(Some(&head), Path::new(&path))).map_err(|e| e.to_string())?;
                let new = apply_suggestions(&text, &replaced)
                    .map_err(|error| format!("{failed}: {error} of {path}"))?;
                if new != text {
                    changed.push((path, new));
                }
            }
            if changed.is_empty() {
                return Err(match one {
                    true => "the file already has the suggestion".to_owned(),
                    false => "the files already have the suggestions".to_owned(),
                });
            }
            let mut github = connect.client().map_err(|e| format!("{failed}: {e}"))?;
            if !(github.still_say(&said_then)).map_err(|e| format!("{failed}: {e}"))? {
                let whose = if one { "its comment" } else { "a comment" };
                return Err(format!("{failed}: {whose} was edited or deleted meanwhile"));
            }
            let credits = authors.iter().filter_map(|author| github.credit(author));
            let body = credits.collect::<Vec<_>>().join("\n");
            let commit = NewCommit {
                repository: &repository,
                branch: &branch,
                expected_head: &head,
                files: &changed,
                headline,
                body: &body,
            };
            let error =
                |e: String| outbox::lost(&may, &e).unwrap_or_else(|| format!("{failed}: {e}"));
            github.commit_files(&commit).map_err(error)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = sent.await;
            // The write is done: a refresh held for it can run (see `DiffView::writes`).
            drop(writing);
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(oid) => {
                        let short = crate::short_rev(&oid);
                        this.pr.chosen.retain(|id| !ids.contains(id));
                        for id in ids {
                            this.pr.committed.insert(id, Some(oid.clone()));
                        }
                        // The branch moved: what is shown is of the old head.
                        this.read_again(window, cx);
                        this.say_done(format!("committed {what} as {short}"), cx);
                    }
                    Err(error) => {
                        for id in &ids {
                            this.pr.committed.remove(id);
                        }
                        // The branch or a comment may not be as shown.
                        this.read_again(window, cx);
                        this.pr.sync_error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// The buttons committing the suggestion in comment `j` of thread `i`, by itself or with
    /// others, or what became of it.
    pub(super) fn commit_button(
        &self,
        i: usize,
        j: usize,
        id: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let committed = self.pr.committed.get(id);
        let thread = (self.pull.as_ref()).and_then(|pull| pull.threads.get(i));
        let comment = thread.and_then(|thread| thread.comments.get(j));
        let several = comment.is_some_and(|c| github::suggestions_in(&c.body) > 1);
        let (label, done) = match committed {
            Some(Some(_)) => ("Committed", true),
            Some(None) => ("Committing...", true),
            None if several => ("Commit first suggestion", false),
            None => ("Commit suggestion", false),
        };
        let chosen = self.pr.chosen.iter().any(|chosen| chosen == id);
        let at = i * 1000 + j;
        let together = (!done).then(|| {
            Button::new(("choose-suggestion", at))
                .debug_selector(move || format!("choose-suggestion-{i}-{j}"))
                .ghost()
                .small()
                .label(match (chosen, several) {
                    (true, _) => "Take out of batch",
                    (false, true) => "Add first to batch",
                    (false, false) => "Add to batch",
                })
                .tooltip("Suggestions added to the batch are committed together")
                .on_click(cx.listener(move |this, _, _, cx| {
                    let result = this.choose_suggestion(i, j, cx);
                    this.report(result, cx);
                }))
        });
        h_flex()
            .gap_1()
            .when(!chosen, |d| {
                d.child(
                    Button::new(("commit-suggestion", at))
                        .ghost()
                        .small()
                        .label(label)
                        .loading(matches!(committed, Some(None)))
                        .disabled(done)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let result = this.commit_suggestion(i, j, window, cx);
                            this.report(result, cx);
                        })),
                )
            })
            .children(together)
            .into_any_element()
    }

    /// The line of the header saying how many suggestions are chosen, with the button that
    /// commits them.
    pub(super) fn chosen_message(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let count = self.chosen_suggestions().len();
        if count == 0 {
            return None;
        }
        let suggestions = crate::activity::counted(count, "suggestion");
        let line = h_flex()
            .debug_selector(|| "chosen-suggestions".into())
            .gap_2()
            .px_3()
            .pb_2()
            .text_sm()
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(format!("{suggestions} in the batch")),
            )
            .child(
                Button::new("commit-chosen")
                    .debug_selector(|| "commit-chosen".into())
                    .primary()
                    .xsmall()
                    .label(format!("Commit {suggestions}"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let result = this.commit_chosen(window, cx);
                        this.report(result, cx);
                    })),
            )
            .child(
                Button::new("drop-chosen")
                    .debug_selector(|| "drop-chosen".into())
                    .ghost()
                    .xsmall()
                    .label("Clear")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pr.chosen.clear();
                        cx.notify();
                    })),
            );
        Some(line)
    }
}
