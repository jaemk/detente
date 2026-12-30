//! What is said on GitHub of the commit a diff shows, over its files (REVIEW-18): read when it is
//! asked for, and commented on.

use std::path::PathBuf;

use detente_core::git::Repo;
use detente_core::github::{CommitComment, Repository};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::input::{InputEvent, TextareaState};
use gpui::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, StyledExt as _,
};
use gpui::component::{h_flex, v_flex};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, ScrollHandle, SharedString, Window, div,
    prelude::*, px,
};

use super::{DiffView, GitHub};
use crate::comments::{markdown_box, take_sent};

/// A comment, and the line of the new version it is on, when it is on one that is there.
pub struct Said {
    pub comment: CommitComment,
    pub line: Option<usize>,
}

/// The comment asked to be gone to: its file, and its line.
pub struct GoToSaid(pub PathBuf, pub Option<usize>);

pub struct CommitTalk {
    repo: Repo,
    /// The commit's whole hash.
    sha: String,
    /// What it is of on GitHub, once read.
    repository: Option<Repository>,
    /// The comments, once read, with how many came before them.
    pub said: Option<Vec<Said>>,
    older: u64,
    pub reading: bool,
    pub posting: bool,
    pub error: Option<String>,
    pub text: Entity<TextareaState>,
    scroll: ScrollHandle,
    /// Counts reads: one that another replaced is dropped.
    turn: u64,
}

impl EventEmitter<GoToSaid> for CommitTalk {}

impl CommitTalk {
    fn new(repo: Repo, sha: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 8)
                .placeholder("Comment on this commit")
        });
        cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter {
                secondary: true, ..
            } => this.post(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        let mut talk = CommitTalk {
            repo,
            sha,
            repository: None,
            said: None,
            older: 0,
            reading: false,
            posting: false,
            error: None,
            text,
            scroll: ScrollHandle::new(),
            turn: 0,
        };
        talk.read(cx);
        talk
    }

    /// How many comments the commit has, once that is read.
    pub fn count(&self) -> Option<u64> {
        Some(self.said.as_ref()?.len() as u64 + self.older)
    }

    fn written(&self, cx: &App) -> bool {
        !self.text.read(cx).value().trim().is_empty()
    }

    /// Reads the comments off the UI thread. A read that fails leaves those there are.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        self.turn += 1;
        self.reading = true;
        cx.notify();
        let (turn, repo, sha) = (self.turn, self.repo.clone(), self.sha.clone());
        let connect = cx.default_global::<GitHub>().clone();
        let read = crate::busy::read("Reading the comments...", cx, async move {
            let (_, repository) = repo.github()?;
            let read = connect.0(&repository.host)?.commit_comments(&repository, &sha)?;
            let older = read.total.saturating_sub(read.comments.len() as u64);
            let said = read.comments.into_iter().map(|comment| {
                let at = comment.path.as_ref().zip(comment.position);
                let line = at.and_then(|(path, at)| repo.line_of_comment(&sha, path, at));
                Said { comment, line }
            });
            Ok::<_, String>((repository, said.collect::<Vec<_>>(), older))
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                if this.turn != turn {
                    return;
                }
                this.reading = false;
                match read {
                    Ok((repository, said, older)) => {
                        this.repository = Some(repository);
                        (this.said, this.older) = (Some(said), older);
                    }
                    // Why a comment was not posted is not covered.
                    Err(error) if this.error.is_none() => this.error = Some(error),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Posts what is written. Refused, it stays in the box.
    pub fn post(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let body = self.text.read(cx).value().trim().to_owned();
        let Some(repository) = self.repository.clone() else {
            return;
        };
        if body.is_empty() || self.posting {
            return;
        }
        (self.posting, self.error) = (true, None);
        cx.notify();
        let connect = cx.default_global::<GitHub>().clone();
        let (sha, sent) = (self.sha.clone(), body.clone());
        let posted = crate::busy::let_finish(
            crate::busy::changing("Posting comment...", cx),
            cx,
            async move {
                let mut client = connect.0(&repository.host)?;
                client.comment_on_commit(&repository, &sha, &sent)
            },
            Result::is_ok,
        );
        cx.spawn_in(window, async move |this, cx| {
            let posted = posted.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.posting = false;
                match posted {
                    Ok(comment) => {
                        take_sent(&this.text, &body, window, cx);
                        let line = None;
                        (this.said.get_or_insert_default()).push(Said { comment, line });
                        this.scroll.scroll_to_bottom();
                    }
                    Err(error) => this.error = Some(error),
                }
                // One running may be from before it, and one whose answer was lost may be there.
                if this.reading || this.error.is_some() {
                    this.read(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The commit's page on GitHub.
    fn page(&self) -> Option<String> {
        let repository = self.repository.as_ref()?;
        Some(format!("{}/commit/{}", repository.url(), self.sha))
    }

    fn comment(&self, i: usize, said: &Said, page: &str, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (border, muted, foreground) = (theme.border, theme.muted_foreground, theme.foreground);
        let comment = &said.comment;
        let author = comment.author.clone().unwrap_or("ghost".into());
        let host = self.repository.as_ref().map_or("", |r| &r.host);
        let place = comment.path.clone().map(|path| {
            let line = said.line;
            let label = match line {
                Some(line) => format!("{}:{line}", path.display()),
                None => path.display().to_string(),
            };
            Button::new(("said-place", i))
                .ghost()
                .xsmall()
                .min_w_0()
                .label(label)
                .tooltip("Go to it")
                .debug_selector(move || format!("said-place-{i}"))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(GoToSaid(path.clone(), line))))
        });
        let url = comment.url.clone();
        let open = Button::new(("said-open", i))
            .ghost()
            .xsmall()
            .icon(IconName::ExternalLink)
            .tooltip("Open it on GitHub, to edit it or react")
            .debug_selector(move || format!("said-open-{i}"))
            .on_click(move |_, _, cx| cx.open_url(&url));
        let body = match &comment.hiding.hidden {
            Some(why) => (div().text_color(muted))
                .child(format!("Hidden on GitHub: {}", why.replace('-', " ")))
                .into_any_element(),
            None => crate::markdown::github(("commit-comment", i), &comment.body, page)
                .into_any_element(),
        };
        v_flex()
            .debug_selector(move || format!("commit-comment-{i}"))
            .gap_1()
            .p_2()
            .border_1()
            .border_color(border)
            .rounded_md()
            .child(
                h_flex()
                    .gap_2()
                    .text_xs()
                    .text_color(muted)
                    .child(crate::avatars::badge(&author).on(host))
                    .child(
                        (div()
                            .min_w_0()
                            .truncate()
                            .font_semibold()
                            .text_color(foreground))
                        .child(author),
                    )
                    .child(div().flex_none().child(crate::chrome::ago(&comment.at)))
                    .children(place)
                    .child(div().flex_1())
                    .child(open),
            )
            .child(div().pl(px(26.)).text_sm().child(body))
            .into_any_element()
    }
}

impl Render for CommitTalk {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The diff keeps its place in a low window.
        let most = px(300.).min(window.viewport_size().height * 0.35);
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let page = self.page().unwrap_or_default();
        let said = self.said.iter().flatten().enumerate();
        let said: Vec<_> = said
            .map(|(i, said)| self.comment(i, said, &page, cx))
            .collect();
        let quiet = |text: String| div().text_sm().text_color(muted).child(text);
        let none = (self.said.as_ref()).is_some_and(Vec::is_empty) && self.older == 0;
        let error = self.error.clone().map(|error| {
            let again = (self.said.is_none()).then(|| {
                Button::new("talk-again")
                    .ghost()
                    .xsmall()
                    .icon(IconName::RefreshCw)
                    .label("Try Again")
                    .disabled(self.reading)
                    .debug_selector(|| "talk-again".into())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.error = None;
                        this.read(cx)
                    }))
            });
            h_flex()
                .debug_selector(|| "talk-error".into())
                .gap_2()
                .child(crate::sign_in::error_line("talk-sign-in", &error, None, cx))
                .children(again)
        });
        let reading = self.said.is_none() && self.reading;
        let writes = self.repository.is_some().then(|| {
            let comment = Button::new("post-commit-comment")
                .primary()
                .small()
                .label("Comment")
                .loading(self.posting)
                .disabled(self.posting || !self.written(cx))
                .debug_selector(|| "post-commit-comment".into())
                .on_click(cx.listener(|this, _, window, cx| this.post(window, cx)));
            v_flex()
                .gap_1()
                .child(markdown_box("commit", &self.text, page.clone()).disabled(self.posting))
                .child(
                    (h_flex().gap_2().items_center())
                        .child(comment)
                        .child(crate::chrome::send_hint(cx)),
                )
        });
        let list = v_flex()
            .id("commit-talk-list")
            .debug_selector(|| "commit-talk-list".into())
            .max_h(most)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .gap_2()
            .when(reading, |d| {
                d.child(crate::busy::placeholder("talk-reading", 2))
            })
            .when(self.older > 0, |d| {
                let older = crate::activity::counted(self.older as usize, "older comment");
                d.child(quiet(format!("{older} on GitHub")))
            })
            .when(none, |d| {
                d.child(quiet("No comments on this commit.".into()))
            })
            .children(said);
        v_flex()
            .debug_selector(|| "commit-talk".into())
            .flex_none()
            .px_3()
            .py_2()
            .gap_2()
            .border_b_1()
            .border_color(border)
            .child(list)
            .children(error)
            .children(writes)
    }
}

impl DiffView {
    /// The comments of the commit shown, while they show.
    pub fn commit_talk(&self) -> Option<&Entity<CommitTalk>> {
        let commit = self.own_commit().filter(|_| self.talk_shown)?;
        self.talks.get(&commit.id)
    }

    /// Shows what is said on GitHub of the commit, reading it again when it was shown before, or
    /// hides it.
    pub fn toggle_commit_talk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.talk_shown = !self.talk_shown;
        match self.commit_talk().cloned() {
            Some(talk) => talk.update(cx, |talk, cx| talk.read(cx)),
            None => self.read_commit_talk(window, cx),
        }
        cx.notify();
    }

    /// Reads the comments of the commit shown while they are to show, and were not read yet. What
    /// is being written on another commit stays with that.
    pub(super) fn read_commit_talk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sha) = self.own_commit().map(|commit| commit.id.clone()) else {
            return;
        };
        if !self.talk_shown || self.talks.contains_key(&sha) {
            return;
        }
        let (repo, id) = (self.repo.clone(), sha.clone());
        let talk = cx.new(|cx| CommitTalk::new(repo, id, window, cx));
        cx.observe(&talk, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&talk, window, |this, _, to: &GoToSaid, window, cx| {
            let GoToSaid(path, line) = to;
            let result = this.show_file(path, *line, window, cx);
            this.report(result, cx);
        })
        .detach();
        self.talks.insert(sha, talk);
    }

    /// Whether a comment on a commit is written and not sent.
    pub(super) fn commit_talk_unsent(&self, cx: &App) -> bool {
        (self.talks.values()).any(|talk| talk.read(cx).written(cx))
    }

    /// The button over a commit's diff that shows its comments.
    pub(super) fn talk_button(&self, cx: &Context<Self>) -> Button {
        let count = self.commit_talk().and_then(|talk| talk.read(cx).count());
        let count = count.filter(|count| *count > 0);
        Button::new("commit-comments")
            .debug_selector(|| "commit-comments".into())
            .ghost()
            .xsmall()
            .icon(IconName::MessageSquare)
            .when_some(count, |b, count| {
                b.label(SharedString::from(count.to_string()))
            })
            .selected(self.talk_shown)
            .tooltip("What is said of the commit on GitHub")
            .on_click(cx.listener(|this, _, window, cx| this.toggle_commit_talk(window, cx)))
    }
}
