//! An issue read in the list panel (REVIEW-1): its description and comments as Markdown, and a
//! box to comment, so it needs no browser.

use detente_core::github::{self, CloseReason, CommentKind, Event, Issue, Reaction, TimelineItem};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui::component::{ActiveTheme, Disableable, Selectable, Sizable, StyledExt, h_flex, v_flex};
use gpui::{AnyElement, App, Context, Entity, Window, div, prelude::*, px};

use std::path::{Path, PathBuf};

use crate::comments::{self, Act, Comments, Found, Open, flip};
use crate::diff::GitHub;
use crate::picker::{self, Pick, Picking};
use crate::workspace::Workspace;

/// The issue shown in the list panel.
pub struct ShownIssue {
    pub number: u64,
    /// The issue, once read.
    pub issue: Option<Issue>,
    /// Whether it is being read.
    pub loading: bool,
    /// Whether a comment is being posted.
    pub posting: bool,
    /// Why it could not be read, or a comment not posted.
    pub error: Option<String>,
    /// The box a comment is written in.
    pub reply: Entity<TextareaState>,
    /// The repository's labels as (node id, name), read with the issue.
    pub repo_labels: Vec<(String, String)>,
    /// Whether the labels to add are listed.
    pub picking: bool,
    /// Whether the issue is being closed, reopened, or labeled.
    pub changing: bool,
    /// Whether why to close it is asked.
    pub closing: bool,
    /// The boxes its title and description are edited in, while they are.
    pub texts: Option<(Entity<InputState>, Entity<TextareaState>)>,
    /// The list of who can be assigned, while it is open.
    assigning: Option<Picking>,
    /// Counts reads, so a read another one replaced is dropped.
    pub read_id: u64,
    /// Comments posted while it was read: the read may be from before them.
    posted: Vec<TimelineItem>,
    /// The node id of the comment being edited.
    pub editing: Option<String>,
    /// The box it is edited in.
    pub edit: Entity<TextareaState>,
    /// Whether the edit is being sent.
    pub saving: bool,
    /// The node id of the comment asked about deleting.
    pub deleting: Option<String>,
    /// The node id of the comment whose reactions to choose from are listed.
    pub reacting: Option<String>,
    /// A comment's node id and why it was not changed, shown under it.
    pub comment_error: Option<(String, String)>,
}

impl ShownIssue {
    /// What is open on its comments.
    fn open_comments(&self) -> Open<'_> {
        Open {
            editing: self.editing.as_deref().map(|id| (id, true)),
            edit: &self.edit,
            saving: self.saving,
            deleting: self.deleting.as_deref(),
            reacting: self.reacting.as_deref(),
        }
    }

    /// Comment `id`, or the description when `id` is the issue's, which is only reacted to.
    fn comment(&mut self, id: &str) -> Option<Found<'_>> {
        let issue = self.issue.as_mut()?;
        if issue.id != id {
            return comments::find(&mut issue.comments, id);
        }
        Some(Found {
            kind: CommentKind::Issue,
            body: &mut issue.body,
            reactions: &mut issue.reactions,
            can_edit: false,
            can_delete: false,
        })
    }

    /// The title and description in the boxes editing them, while they are not the issue's.
    fn unsaved_texts(&self, cx: &App) -> Option<(String, String)> {
        let (title, body) = self.texts.as_ref()?;
        let issue = self.issue.as_ref()?;
        let (title, body) = (title.read(cx).value(), body.read(cx).value());
        let same = title.trim() == issue.title.trim() && body.trim() == issue.body.trim();
        (!same).then(|| (title.to_string(), body.to_string()))
    }

    /// The comment being edited and the text in its box, while that is not the comment's.
    fn unsaved_edit(&self, cx: &App) -> Option<(String, String)> {
        let id = self.editing.as_ref()?;
        let text = self.edit.read(cx).value().to_string();
        let same = (self.issue.iter())
            .flat_map(|issue| &issue.comments)
            .any(|c| {
                comment_id(c) == Some(id) && c.body().is_some_and(|b| b.trim() == text.trim())
            });
        (!same).then(|| (id.clone(), text))
    }
}

/// The id of `item` when it is a comment.
fn comment_id(item: &TimelineItem) -> Option<&str> {
    match &item.event {
        Event::Comment { id, .. } => Some(id),
        _ => None,
    }
}

/// Whether `comments` has the comment `item`.
fn has_comment(comments: &[TimelineItem], item: &TimelineItem) -> bool {
    let id = comment_id(item);
    id.is_some() && comments.iter().any(|c| comment_id(c) == id)
}

impl Comments for Workspace {
    fn act(&mut self, act: Act, _panel: bool, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Edit(id) => self.edit_issue_comment(Some(&id), window, cx),
            Act::CancelEdit => self.edit_issue_comment(None, window, cx),
            Act::SaveEdit => self.save_issue_edit(window, cx),
            Act::Delete(id) => self.delete_issue_comment(&id, window, cx),
            Act::React(id, content) => self.react_to_issue_comment(&id, &content, window, cx),
            Act::AskDelete(id) => {
                if let Some(shown) = self.pull_list.as_mut().and_then(|l| l.issue.as_mut()) {
                    shown.deleting = id;
                }
            }
            Act::Pick(id) => {
                if let Some(shown) = self.pull_list.as_mut().and_then(|l| l.issue.as_mut()) {
                    let open = shown.reacting.as_ref() == Some(&id);
                    shown.reacting = (!open).then_some(id);
                }
            }
        }
        cx.notify();
    }
}

impl Workspace {
    /// Shows issue `number` of the listed repository in the list panel, reading it.
    pub fn open_issue(&mut self, number: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_issue_draft(cx);
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        // The box holds the draft while the issue is shown.
        let key = (list.repo.root().to_path_buf(), number);
        let draft = self.issue_drafts.remove(&key);
        let (editing, edited) = self.issue_edits.remove(&key).unzip();
        let mut text_box = |placeholder: &'static str, text: Option<String>| {
            let state = cx.new(|cx| {
                let mut state = TextareaState::new(window, cx)
                    .auto_grow(2, 8)
                    .placeholder(placeholder);
                if let Some(text) = text {
                    state.set_value(text, window, cx);
                }
                state
            });
            cx.observe(&state, |_, _, cx| cx.notify()).detach();
            state
        };
        let reply = text_box("Comment", draft);
        let edit = text_box("", edited);
        // The box takes secondary-enter: it posts the comment.
        cx.subscribe_in(&reply, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter {
                secondary: true, ..
            } = event
            {
                this.post_issue_comment(window, cx);
            }
        })
        .detach();
        cx.subscribe_in(&edit, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter {
                secondary: true, ..
            } = event
            {
                this.save_issue_edit(window, cx);
            }
        })
        .detach();
        let texts = self.issue_texts.remove(&key);
        list.issue = Some(ShownIssue {
            number,
            issue: None,
            loading: false,
            posting: false,
            error: None,
            reply,
            repo_labels: Vec::new(),
            picking: false,
            changing: false,
            closing: false,
            texts: None,
            assigning: None,
            read_id: 0,
            posted: Vec::new(),
            editing,
            edit,
            saving: false,
            deleting: None,
            reacting: None,
            comment_error: None,
        });
        self.read_issue(cx);
        if let Some((title, body)) = texts {
            self.make_issue_boxes(title, body, window, cx);
        }
    }

    /// Reads the shown issue again, off the UI thread.
    pub fn read_issue(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        let root = list.repo.root().to_path_buf();
        let Some(shown) = list.issue.as_mut() else {
            return;
        };
        shown.loading = true;
        shown.error = None;
        shown.read_id = crate::pulls::next_read();
        let (number, read_id) = (shown.number, shown.read_id);
        let connect = cx.default_global::<GitHub>().clone();
        let at = root.clone();
        let read = cx.background_spawn(async move {
            let repo = detente_core::git::Repo::discover(&at).map_err(|e| e.to_string())?;
            let (_, repository) = repo.github()?;
            let mut client = connect.0()?;
            let issue = client.issue(&repository, number)?;
            // Best effort: the issue shows without the labels to add.
            let labels = client.repo_labels(&repository).unwrap_or_default();
            Ok::<_, String>((issue, labels))
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                // A read another one replaced is dropped.
                let Some(shown) =
                    (this.shown_issue(&root, number)).filter(|s| s.read_id == read_id)
                else {
                    return;
                };
                shown.loading = false;
                match read {
                    Ok((issue, labels)) => {
                        // The issue's row in the search results shows it as now read.
                        if let Some(row) = this.issue_row(&root, number) {
                            row.state = issue.state.clone();
                            row.title = issue.title.clone();
                            row.labels = issue.labels.clone();
                        }
                        if let Some(shown) = this.shown_issue(&root, number) {
                            let mut issue = issue;
                            // Read from before a comment was posted: it still shows.
                            for item in shown.posted.drain(..) {
                                if !has_comment(&issue.comments, &item) {
                                    issue.comments.push(item);
                                }
                            }
                            let comments = issue.comments.len() as u64;
                            let has = |id: &String| {
                                (issue.comments.iter()).any(|c| comment_id(c) == Some(id))
                            };
                            if shown.editing.as_ref().is_some_and(|id| !has(id)) {
                                shown.editing = None;
                                shown.error = Some("the comment being edited was deleted".into());
                            }
                            shown.issue = Some(issue);
                            shown.repo_labels = labels;
                            this.set_row_comments(&root, number, comments);
                        }
                    }
                    Err(error) => shown.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks why to close the shown issue, or stops asking.
    pub fn ask_issue_close(&mut self, ask: bool, cx: &mut Context<Self>) {
        if let Some(shown) = self.pull_list.as_mut().and_then(|l| l.issue.as_mut()) {
            shown.closing = ask;
        }
        cx.notify();
    }

    /// Closes the shown issue for `reason`, then reads it again.
    pub fn end_issue(&mut self, reason: CloseReason, cx: &mut Context<Self>) {
        if let Some(shown) = self.pull_list.as_mut().and_then(|l| l.issue.as_mut()) {
            shown.closing = false;
        }
        self.change_issue(cx, move |client, id| client.close_issue(id, reason));
    }

    /// Reopens the shown issue, then reads it again.
    pub fn reopen_issue(&mut self, cx: &mut Context<Self>) {
        self.change_issue(cx, |client, id| client.reopen_issue(id));
    }

    /// Puts `title` and `body` in boxes over the shown issue's, to edit them.
    fn make_issue_boxes(
        &mut self,
        title: String,
        body: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shown) = self.pull_list.as_mut().and_then(|l| l.issue.as_mut()) else {
            return;
        };
        let title_box = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("Title");
            state.set_value(title, window, cx);
            state
        });
        let body_box = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .auto_grow(4, 16)
                .placeholder("Description, in Markdown");
            state.set_value(body, window, cx);
            state
        });
        cx.observe(&title_box, |_, _, cx| cx.notify()).detach();
        cx.observe(&body_box, |_, _, cx| cx.notify()).detach();
        // secondary-enter in either box saves.
        let sent = |event: &InputEvent| {
            matches!(
                event,
                InputEvent::PressEnter {
                    secondary: true,
                    ..
                }
            )
        };
        cx.subscribe_in(&title_box, window, move |this, _, event, _, cx| {
            if sent(event) {
                this.save_issue_texts(cx);
            }
        })
        .detach();
        cx.subscribe_in(&body_box, window, move |this, _, event, _, cx| {
            if sent(event) {
                this.save_issue_texts(cx);
            }
        })
        .detach();
        shown.texts = Some((title_box, body_box));
        cx.notify();
    }

    /// Opens boxes editing the shown issue's title and description, when the viewer may.
    pub fn edit_issue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.pull_list.as_ref().and_then(|l| l.issue.as_ref());
        let Some(issue) = (shown.filter(|s| s.texts.is_none()))
            .and_then(|s| s.issue.as_ref())
            .filter(|i| i.can_edit)
        else {
            return;
        };
        let (title, body) = (issue.title.clone(), issue.body.clone());
        self.make_issue_boxes(title, body, window, cx);
        let shown = self.pull_list.as_ref().and_then(|l| l.issue.as_ref());
        if let Some((title, _)) = shown.and_then(|s| s.texts.clone()) {
            title.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    /// Closes the boxes editing the shown issue's title and description, dropping their text.
    pub fn cancel_issue_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(shown) = self.pull_list.as_mut().and_then(|l| l.issue.as_mut()) {
            shown.texts = None;
        }
        cx.notify();
    }

    /// Saves the title and description in the boxes, which close once GitHub has them.
    pub fn save_issue_texts(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = self.pull_list.as_mut().and_then(|l| l.issue.as_mut()) else {
            return;
        };
        let Some((title, body)) = &shown.texts else {
            return;
        };
        let title = title.read(cx).value().trim().to_owned();
        let body = body.read(cx).value().trim().to_owned();
        if title.is_empty() {
            shown.error = Some("it needs a title".into());
            cx.notify();
            return;
        }
        self.change_issue_then(
            cx,
            move |client, id| client.update_issue(id, &title, &body),
            |shown| shown.texts = None,
        );
    }

    /// Lists who can be assigned to the shown issue, or hides the list.
    pub fn toggle_assignee_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.pull_list.as_mut().and_then(|l| l.issue.as_mut()) else {
            return;
        };
        cx.notify();
        if shown.assigning.take().is_some() || !shown.issue.as_ref().is_some_and(|i| i.can_edit) {
            return;
        }
        let ask = Self::read_assignee_picker;
        shown.assigning = Some(Picking::new(Pick::Assignee, ask, window, cx));
        self.read_assignee_picker(cx);
    }

    /// Reads who the open list offers, off the UI thread.
    fn read_assignee_picker(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        let (root, repository) = (list.repo.root().to_path_buf(), list.repository.clone());
        let Some(shown) = list.issue.as_mut() else {
            return;
        };
        let number = shown.number;
        let (Some(repository), Some(picking)) = (repository, shown.assigning.as_mut()) else {
            return;
        };
        let (read_id, read) = picking.read(repository, cx);
        cx.spawn(async move |this, cx| {
            let found = read.await;
            let _ = this.update(cx, |this, cx| {
                let shown = this.shown_issue(&root, number);
                if let Some(picking) = shown.and_then(|s| s.assigning.as_mut()) {
                    picking.take(read_id, found);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Assigns the user with node id `user` to the shown issue, or takes them off.
    pub fn assign_issue(&mut self, user: String, add: bool, cx: &mut Context<Self>) {
        self.change_issue_then(
            cx,
            move |client, id| client.set_assignees(id, &[user], add),
            |shown| shown.assigning = None,
        );
    }

    /// Adds `body` to the shown issue's comment box quoted, and focuses the box.
    pub fn quote_in_issue(&mut self, body: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.pull_list.as_ref().and_then(|l| l.issue.as_ref()) else {
            return;
        };
        shown.reply.update(cx, |state, cx| {
            let text = comments::quoting(&state.value(), body);
            state.set_value(text, window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    /// Lists the labels to add to the shown issue, or hides them.
    pub fn toggle_label_picker(&mut self, cx: &mut Context<Self>) {
        if let Some(shown) = self.pull_list.as_mut().and_then(|l| l.issue.as_mut()) {
            shown.picking = !shown.picking;
        }
        cx.notify();
    }

    /// Removes label `name` from the shown issue when it has it, else adds it, then reads the
    /// issue again.
    pub fn toggle_issue_label(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(shown) = self.pull_list.as_mut().and_then(|l| l.issue.as_mut()) else {
            return;
        };
        let Some(issue) = shown.issue.as_ref() else {
            return;
        };
        // A label the issue has is removed by its own id, so it need not be among the
        // repository's labels read; one to add must be.
        let applied = issue.labels.iter().position(|n| n == name);
        let label = match applied {
            Some(at) => issue.label_ids.get(at),
            None => shown
                .repo_labels
                .iter()
                .find(|(_, n)| n == name)
                .map(|(id, _)| id),
        };
        let Some(label) = label else {
            shown.error = Some(format!("no label {name} in the repository"));
            cx.notify();
            return;
        };
        let add = applied.is_none();
        let labels = vec![label.clone()];
        shown.picking = false;
        self.change_issue(cx, move |client, id| client.set_labels(id, &labels, add));
    }

    /// Runs `change` on the shown issue's node id off the UI thread, then reads it again; a
    /// failure shows in the panel.
    fn change_issue(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut github::Client, &str) -> Result<(), String> + Send + 'static,
    ) {
        self.change_issue_then(cx, change, |_| {});
    }

    /// As `change_issue`, running `done` on the shown issue once GitHub has the change.
    fn change_issue_then(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut github::Client, &str) -> Result<(), String> + Send + 'static,
        done: impl FnOnce(&mut ShownIssue) + 'static,
    ) {
        let Some((root, number)) = self.shown_key() else {
            return;
        };
        let Some(shown) = self.shown_issue(&root, number) else {
            return;
        };
        let Some(issue) = shown.issue.as_ref() else {
            return;
        };
        if shown.changing {
            return;
        }
        shown.changing = true;
        shown.error = None;
        let id = issue.id.clone();
        let connect = cx.default_global::<GitHub>().clone();
        let changed = cx.background_spawn(async move { change(&mut connect.0()?, &id) });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let changed = changed.await;
            let _ = this.update(cx, |this, cx| {
                let Some(shown) = this.shown_issue(&root, number) else {
                    return;
                };
                shown.changing = false;
                match changed {
                    Ok(()) => {
                        done(shown);
                        this.read_issue(cx);
                    }
                    Err(error) => shown.error = Some(format!("not changed: {error}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Goes back from the shown issue to the list.
    /// The focus moves to the list's search box (else the shown view), as the comment box it
    /// may have been in goes away.
    pub fn close_issue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_issue_draft(cx);
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        list.issue = None;
        match list.search.as_ref().map(|s| s.input.clone()) {
            Some(input) => input.update(cx, |input, cx| input.focus(window, cx)),
            None => {
                if let Some(view) = self.active_view() {
                    window.focus(&view.focus_handle(cx), cx);
                }
            }
        }
        cx.notify();
    }

    /// Posts what is written in the shown issue's box as a comment, adding it below the others
    /// and emptying the box once GitHub has it.
    pub fn post_issue_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((root, number)) = self.shown_key() else {
            return;
        };
        let Some(shown) = self.shown_issue(&root, number) else {
            return;
        };
        let body = shown.reply.read(cx).value().trim().to_owned();
        let Some(issue) = shown.issue.as_ref() else {
            return;
        };
        if body.is_empty() || shown.posting {
            return;
        }
        shown.posting = true;
        shown.error = None;
        let id = issue.id.clone();
        let connect = cx.default_global::<GitHub>().clone();
        let sent = body.clone();
        let posted = cx.background_spawn(async move { connect.0()?.add_comment(&id, &sent) });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let posted = posted.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(shown) = this.shown_issue(&root, number) else {
                    // Kept as a draft when the issue was left: posted, it is not kept to be
                    // posted again.
                    let key = (root, number);
                    let draft = this.issue_drafts.get(&key);
                    if posted.is_ok() && draft.is_some_and(|d| d.trim() == body) {
                        this.issue_drafts.remove(&key);
                    }
                    return;
                };
                shown.posting = false;
                match posted {
                    Ok(comment) => {
                        // A read running now may be from before it.
                        if shown.loading {
                            shown.posted.push(comment.clone());
                        }
                        // A read that ended meanwhile may have it already.
                        let comments = shown.issue.as_mut().map(|issue| {
                            if !has_comment(&issue.comments, &comment) {
                                issue.comments.push(comment);
                            }
                            issue.comments.len() as u64
                        });
                        // Emptied only while it holds what was posted, not what was typed since.
                        let reply = shown.reply.clone();
                        if reply.read(cx).value().trim() == body {
                            reply.update(cx, |state, cx| state.set_value("", window, cx));
                        }
                        if let Some(comments) = comments {
                            this.set_row_comments(&root, number, comments);
                        }
                    }
                    Err(error) => shown.error = Some(format!("not posted: {error}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows `comments` as the count of comments of issue `number`'s row in the search results,
    /// while they are of the work tree at `root`.
    fn set_row_comments(&mut self, root: &Path, number: u64, comments: u64) {
        if let Some(row) = self.issue_row(root, number) {
            row.comments = comments;
        }
    }

    /// Issue `number`'s row in the search results, while they are of the work tree at `root`.
    fn issue_row(&mut self, root: &Path, number: u64) -> Option<&mut github::Item> {
        (self.pull_list.as_mut())
            .filter(|l| l.repo.root() == root)
            .and_then(|l| l.search.as_mut())
            .and_then(|s| s.items.iter_mut().find(|i| i.number == number))
    }

    /// The listed work tree's root and the shown issue's number, naming the issue.
    fn shown_key(&self) -> Option<(PathBuf, u64)> {
        let list = self.pull_list.as_ref()?;
        let shown = list.issue.as_ref()?;
        Some((list.repo.root().to_path_buf(), shown.number))
    }

    /// Keeps what is written in the shown issue's box, to give it back when the issue is shown
    /// again: called before the box goes away.
    pub(crate) fn keep_issue_draft(&mut self, cx: &Context<Self>) {
        let Some(list) = self.pull_list.as_ref() else {
            return;
        };
        let Some(shown) = list.issue.as_ref() else {
            return;
        };
        let key = (list.repo.root().to_path_buf(), shown.number);
        let text = shown.reply.read(cx).value().to_string();
        match shown.unsaved_texts(cx) {
            Some(texts) => self.issue_texts.insert(key.clone(), texts),
            // Not read yet: what was given back to the boxes stays kept.
            None if shown.issue.is_none() && shown.texts.is_some() => {
                let kept = (shown.texts.as_ref()).map(|(title, body)| {
                    (
                        title.read(cx).value().to_string(),
                        body.read(cx).value().to_string(),
                    )
                });
                kept.and_then(|kept| self.issue_texts.insert(key.clone(), kept))
            }
            None => self.issue_texts.remove(&key),
        };
        match shown.unsaved_edit(cx) {
            Some(edit) => self.issue_edits.insert(key.clone(), edit),
            None => self.issue_edits.remove(&key),
        };
        if text.trim().is_empty() {
            self.issue_drafts.remove(&key);
        } else {
            self.issue_drafts.insert(key, text);
        }
    }

    /// Whether a comment is written on an issue and not posted, or edited and not saved: in the
    /// shown issue's boxes, or kept from one shown before.
    pub(crate) fn has_unposted(&self, cx: &App) -> bool {
        let shown = self.pull_list.as_ref().and_then(|l| l.issue.as_ref());
        !self.issue_drafts.is_empty()
            || !self.issue_edits.is_empty()
            || !self.issue_texts.is_empty()
            || shown.is_some_and(|s| {
                !s.reply.read(cx).value().trim().is_empty()
                    || s.unsaved_edit(cx).is_some()
                    || s.unsaved_texts(cx).is_some()
            })
    }

    /// Opens the box editing the shown issue's comment `id`, holding its text; `None` closes
    /// it.
    pub fn edit_issue_comment(
        &mut self,
        id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(list) = self.pull_list.as_mut() else {
            return;
        };
        let focus = list.focus_handle().clone();
        let Some(shown) = list.issue.as_mut() else {
            return;
        };
        shown.comment_error = None;
        cx.notify();
        let Some(id) = id else {
            shown.editing = None;
            window.focus(&focus, cx);
            return;
        };
        let Some(body) = (shown.comment(id).filter(|c| c.can_edit)).map(|c| c.body.clone()) else {
            return;
        };
        shown.editing = Some(id.to_owned());
        shown.edit.update(cx, |state, cx| {
            state.set_value(body, window, cx);
            state.focus(window, cx);
        });
    }

    /// Sends the edit box's text as its comment's. Once GitHub has it the comment shows it and,
    /// unless more was typed meanwhile, the box closes.
    pub fn save_issue_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.pull_list.as_mut().and_then(|l| l.issue.as_mut()) else {
            return;
        };
        let Some(id) = shown.editing.clone().filter(|_| !shown.saving) else {
            return;
        };
        let body = shown.edit.read(cx).value().trim().to_owned();
        if body.is_empty() {
            let error = "the comment is empty: delete it instead".into();
            shown.comment_error = Some((id, error));
            cx.notify();
            return;
        }
        shown.saving = true;
        let (sent_id, sent) = (id.clone(), body.clone());
        self.change_comment(
            &id,
            "edit the comment",
            move |client| client.edit_comment(CommentKind::Issue, &sent_id, &sent),
            move |this, key, id, ok, window, cx| {
                let Some(shown) = this.shown_issue(&key.0, key.1) else {
                    // Kept when the issue was left: saved, it is not kept to be saved again.
                    let kept = this.issue_edits.get(key);
                    if ok && kept.is_some_and(|(e, text)| e == id && text.trim() == body) {
                        this.issue_edits.remove(key);
                    }
                    return;
                };
                shown.saving = false;
                if !ok {
                    return;
                }
                if let Some(found) = shown.comment(id) {
                    *found.body = body.clone();
                }
                let open = shown.editing.as_deref() == Some(id);
                if open && shown.edit.read(cx).value().trim() == body {
                    this.edit_issue_comment(None, window, cx);
                }
            },
            window,
            cx,
        );
    }

    /// Deletes the shown issue's comment `id` on GitHub, then takes it out here.
    pub fn delete_issue_comment(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.pull_list.as_mut().and_then(|l| l.issue.as_mut()) else {
            return;
        };
        shown.deleting = None;
        if !shown.comment(id).is_some_and(|c| c.can_delete) {
            return;
        }
        let sent = id.to_owned();
        self.change_comment(
            id,
            "delete the comment",
            move |client| client.delete_comment(CommentKind::Issue, &sent),
            |this, key, id, ok, _, _| {
                let Some(shown) = this.shown_issue(&key.0, key.1).filter(|_| ok) else {
                    return;
                };
                if shown.editing.as_deref() == Some(id) {
                    shown.editing = None;
                }
                shown.posted.retain(|c| comment_id(c) != Some(id));
                if let Some(issue) = shown.issue.as_mut() {
                    issue.comments.retain(|c| comment_id(c) != Some(id));
                    let comments = issue.comments.len() as u64;
                    this.set_row_comments(&key.0, key.1, comments);
                }
            },
            window,
            cx,
        );
    }

    /// Adds the user's reaction `content` to the shown issue's comment `id`, or takes it away
    /// when they have it, here and then on GitHub; when GitHub refuses, it goes back.
    pub fn react_to_issue_comment(
        &mut self,
        id: &str,
        content: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shown) = self.pull_list.as_mut().and_then(|l| l.issue.as_mut()) else {
            return;
        };
        shown.reacting = None;
        let Some(found) = shown.comment(id) else {
            return;
        };
        let has = |r: &Reaction| r.content == content && r.viewer;
        let add = !found.reactions.iter().any(has);
        flip(found.reactions, content, add);
        let (sent_id, sent) = (id.to_owned(), content.to_owned());
        let content = content.to_owned();
        self.change_comment(
            id,
            if add {
                "react"
            } else {
                "take the reaction away"
            },
            move |client| client.react(&sent_id, &sent, add),
            move |this, key, id, ok, _, _| {
                // Also when it went: the issue may have been read meanwhile, from before it.
                let shown = this.shown_issue(&key.0, key.1);
                if let Some(found) = shown.and_then(|s| s.comment(id)) {
                    flip(found.reactions, &content, add == ok);
                }
            },
            window,
            cx,
        );
    }

    /// Runs `change` about the shown issue's comment `id` off the UI thread, then `done` with
    /// the issue's key, the comment, and whether GitHub took it. A failure shows under the
    /// comment as `could not {what}`.
    fn change_comment(
        &mut self,
        id: &str,
        what: &'static str,
        change: impl FnOnce(&mut github::Client) -> Result<(), String> + Send + 'static,
        done: impl FnOnce(&mut Self, &(PathBuf, u64), &str, bool, &mut Window, &mut Context<Self>)
        + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.shown_key() else {
            return;
        };
        if let Some(shown) = self.shown_issue(&key.0, key.1) {
            shown.comment_error = None;
        }
        let id = id.to_owned();
        let connect = cx.default_global::<GitHub>().clone();
        let changed = cx.background_spawn(async move { change(&mut connect.0()?) });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let changed = changed.await;
            let _ = this.update_in(cx, |this, window, cx| {
                done(this, &key, &id, changed.is_ok(), window, cx);
                if let Some(shown) = this.shown_issue(&key.0, key.1) {
                    match changed {
                        // A read running now may be from before the change.
                        Ok(()) if shown.loading => this.read_issue(cx),
                        Ok(()) => {}
                        Err(error) => {
                            shown.comment_error = Some((id, format!("could not {what}: {error}")));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The shown issue, while it is issue `number` of the work tree at `root`'s repository.
    fn shown_issue(&mut self, root: &Path, number: u64) -> Option<&mut ShownIssue> {
        self.pull_list
            .as_mut()
            .filter(|l| l.repo.root() == root)
            .and_then(|l| l.issue.as_mut())
            .filter(|shown| shown.number == number)
    }

    /// The list panel's view of the shown issue.
    pub(crate) fn issue_panel(&self, shown: &ShownIssue, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger, success, tint, border, fg) = (
            theme.muted_foreground,
            theme.danger,
            theme.success,
            theme.sidebar,
            theme.border,
            theme.foreground,
        );
        let url = shown.issue.as_ref().map(|issue| issue.url.clone());
        let header = h_flex()
            .justify_between()
            .text_sm()
            .text_color(muted)
            .child(
                Button::new("issue-back")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronLeft)
                    .label("Issues")
                    .tooltip("Back to the issues")
                    .on_click(cx.listener(|this, _, window, cx| this.close_issue(window, cx))),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new("issue-refresh")
                            .ghost()
                            .xsmall()
                            .icon(IconName::RefreshCw)
                            .loading(shown.loading)
                            .tooltip("Read the issue again")
                            .on_click(cx.listener(|this, _, _, cx| this.read_issue(cx))),
                    )
                    .children(url.map(|url| {
                        Button::new("issue-github")
                            .ghost()
                            .xsmall()
                            .icon(IconName::ExternalLink)
                            .tooltip("Open it on GitHub")
                            .on_click(move |_, _, cx| cx.open_url(&url))
                    })),
            );
        let mut body = v_flex().gap_2().child(header);
        if let Some(issue) = &shown.issue {
            let open = issue.state == "open";
            let state =
                crate::chrome::chip(issue.state.clone(), if open { success } else { muted });
            let author = issue.author.clone().unwrap_or("someone".into());
            let about = self.issue_assignees(shown, issue, cx);
            // Who wrote it and when, over what they wrote.
            let card = |who: String, when: String, shown: AnyElement| {
                v_flex()
                    .gap_1()
                    .p_2()
                    .bg(tint)
                    .border_1()
                    .border_color(border)
                    .rounded_md()
                    .child(
                        h_flex()
                            .gap_2()
                            .text_xs()
                            .child(crate::chrome::avatar(&who))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_semibold()
                                    .text_color(fg)
                                    .child(who),
                            )
                            .child(div().flex_none().text_color(muted).child(when)),
                    )
                    .child(div().pl(px(26.)).child(shown))
            };
            let markdown = |id: (&'static str, usize), text: String| {
                crate::chrome::github_markdown(id, &text, &issue.url).into_any_element()
            };
            let labels = self.issue_labels(shown, issue, cx);
            let open_comments = shown.open_comments();
            let quote = |id: &str, body: &str| {
                let body = body.to_owned();
                Button::new(gpui::ElementId::Name(format!("quote-{id}").into()))
                    .ghost()
                    .xsmall()
                    .label("Quote")
                    .tooltip("Quote it in your comment")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.quote_in_issue(&body, window, cx)
                    }))
            };
            let edit = (issue.can_edit && shown.texts.is_none()).then(|| {
                Button::new("issue-edit")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Pencil)
                    .tooltip("Edit the title and description")
                    .on_click(cx.listener(|this, _, window, cx| this.edit_issue(window, cx)))
            });
            let title = match &shown.texts {
                Some((title, _)) => Input::new(title).small().into_any_element(),
                None => div()
                    .font_semibold()
                    .child(format!("#{} {}", issue.number, issue.title))
                    .into_any_element(),
            };
            let editing = shown.texts.as_ref().map(|(_, body)| {
                let save = Button::new("issue-save")
                    .primary()
                    .small()
                    .label(if shown.changing { "Saving..." } else { "Save" })
                    .disabled(shown.changing)
                    .on_click(cx.listener(|this, _, _, cx| this.save_issue_texts(cx)));
                let cancel = Button::new("issue-cancel")
                    .ghost()
                    .small()
                    .label("Cancel")
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_issue_edit(cx)));
                v_flex().gap_2().child(Textarea::new(body)).child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(save)
                        .child(cancel)
                        .child(crate::chrome::send_hint(cx)),
                )
            });
            let read = v_flex()
                .gap_1()
                .child(markdown(
                    ("issue-body", issue.number as usize),
                    if issue.body.is_empty() {
                        "_No description._".into()
                    } else {
                        issue.body.clone()
                    },
                ))
                .child(comments::footer(
                    &open_comments,
                    &issue.id,
                    false,
                    false,
                    &issue.reactions,
                    true,
                    (!issue.body.trim().is_empty()).then(|| quote(&issue.id, &issue.body)),
                    cx,
                ));
            let description = match editing {
                Some(editing) => editing.into_any_element(),
                None => read.into_any_element(),
            };
            body = body
                .child(
                    h_flex()
                        .items_start()
                        .gap_2()
                        .child(div().pt(px(2.)).child(state))
                        .child(div().flex_1().min_w_0().child(title))
                        .children(edit),
                )
                .children(about)
                .child(labels)
                .child(card(
                    author,
                    format!("opened {}", date(&issue.created_at)),
                    description,
                ))
                .children(issue.comments.iter().enumerate().filter_map(|(i, item)| {
                    let Event::Comment {
                        id,
                        body,
                        can_edit,
                        can_delete,
                        reactions,
                        ..
                    } = &item.event
                    else {
                        return None;
                    };
                    let who = item.actor.clone().unwrap_or("someone".into());
                    let text = markdown(("issue-comment", i), body.clone());
                    let quote = quote(id, body);
                    let error = (shown.comment_error.as_ref())
                        .filter(|(at, _)| at == id)
                        .map(|(_, error)| error.clone());
                    let shown = v_flex()
                        .gap_1()
                        .child(comments::body(&open_comments, id, true, text, None, cx))
                        .child(comments::footer(
                            &open_comments,
                            id,
                            *can_edit,
                            *can_delete,
                            reactions,
                            true,
                            Some(quote),
                            cx,
                        ))
                        .children(error.map(|e| div().text_xs().text_color(danger).child(e)));
                    Some(card(who, date(&item.at), shown.into_any_element()))
                }))
                .children(
                    (shown.comment_error.as_ref())
                        .filter(|(at, _)| *at == issue.id)
                        .map(|(_, error)| div().text_xs().text_color(danger).child(error.clone())),
                )
                .child(Textarea::new(&shown.reply))
                .child(self.issue_actions(shown, open, cx));
        } else if shown.loading {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(format!("reading #{}...", shown.number)),
            );
        }
        body.children(
            shown
                .error
                .clone()
                .map(|error| div().text_xs().text_color(danger).child(error)),
        )
        .into_any_element()
    }
}

impl Workspace {
    /// The buttons under the shown issue's comment box: closing or reopening it, and posting.
    fn issue_actions(&self, shown: &ShownIssue, open: bool, cx: &Context<Self>) -> AnyElement {
        let row = h_flex().flex_wrap().justify_end().gap_2();
        if shown.closing && open {
            let end = |id: &'static str, label: &'static str, reason: CloseReason| {
                Button::new(id)
                    .small()
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.end_issue(reason, cx)))
            };
            let not_yet = Button::new("issue-not-yet")
                .small()
                .ghost()
                .label("Not yet")
                .on_click(cx.listener(|this, _, _, cx| this.ask_issue_close(false, cx)));
            return row
                .child(end(
                    "issue-completed",
                    "Close as completed",
                    CloseReason::Completed,
                ))
                .child(end(
                    "issue-not-planned",
                    "Close as not planned",
                    CloseReason::NotPlanned,
                ))
                .child(not_yet)
                .into_any_element();
        }
        let blank = shown.reply.read(cx).value().trim().is_empty();
        let state = Button::new("issue-state")
            .small()
            .ghost()
            .icon(if open {
                IconName::CircleX
            } else {
                IconName::CircleDot
            })
            .label(match (shown.changing, open) {
                (true, _) => "Changing",
                (false, true) => "Close issue",
                (false, false) => "Reopen issue",
            })
            .on_click(cx.listener(move |this, _, _, cx| match open {
                true => this.ask_issue_close(true, cx),
                false => this.reopen_issue(cx),
            }));
        let comment = Button::new("issue-comment")
            .small()
            .primary()
            .label(if shown.posting { "Posting" } else { "Comment" })
            .disabled(blank || shown.posting)
            .on_click(cx.listener(|this, _, window, cx| this.post_issue_comment(window, cx)));
        row.child(state)
            .child(comment)
            .child(crate::chrome::send_hint(cx))
            .into_any_element()
    }

    /// Who the shown issue is assigned to. One the viewer may edit has them as pills that
    /// take them off, and a button listing who to add.
    fn issue_assignees(
        &self,
        shown: &ShownIssue,
        issue: &Issue,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = cx.theme();
        let (muted, fg) = (theme.muted_foreground, theme.foreground);
        if issue.assignees.is_empty() && !issue.can_edit {
            return None;
        }
        let assigned = issue.assignees.iter().enumerate().map(|(i, name)| {
            let id = issue.assignee_ids.get(i).filter(|_| issue.can_edit);
            let Some(id) = id.cloned() else {
                return h_flex()
                    .gap_1()
                    .child(crate::chrome::avatar(name))
                    .child(div().text_color(fg).child(name.clone()))
                    .into_any_element();
            };
            let selector = format!("unassign-{id}");
            picker::pill(("issue-assignee", i), name, IconName::X, "Unassign", cx)
                .debug_selector(move || selector)
                .on_click(
                    cx.listener(move |this, _, _, cx| this.assign_issue(id.clone(), false, cx)),
                )
                .into_any_element()
        });
        let assigned: Vec<AnyElement> = assigned.collect();
        let add = issue.can_edit.then(|| {
            let open = shown.assigning.is_some();
            picker::add_button(Pick::Assignee, open, cx, |this, window, cx| {
                this.toggle_assignee_picker(window, cx)
            })
        });
        let list = shown.assigning.as_ref().map(|picking| {
            let applied = |id: &str, _: &str| issue.assignee_ids.iter().any(|a| a == id);
            picking.list(applied, cx, |this: &mut Self, (id, _), _, cx| {
                this.assign_issue(id, true, cx)
            })
        });
        let row = h_flex()
            .flex_wrap()
            .gap_1()
            .items_center()
            .text_xs()
            .text_color(muted)
            .child(match assigned.is_empty() {
                true => "assignees",
                false => "assigned to",
            })
            .children(assigned)
            .children(add);
        Some(
            v_flex()
                .gap_1()
                .child(row)
                .children(list)
                .into_any_element(),
        )
    }

    /// The shown issue's labels, each a button that removes it, then `+ Label`, which lists
    /// the repository's other labels to add.
    fn issue_labels(
        &self,
        shown: &ShownIssue,
        issue: &Issue,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        // A label as a pill that adds or removes it, with `icon` after its name.
        let pill = |id: (&'static str, usize), name: &String, icon: IconName, tip: &'static str| {
            let label = name.clone();
            crate::picker::pill(id, name, icon, tip, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_issue_label(&label, cx)))
        };
        let applied: Vec<_> = issue
            .labels
            .iter()
            .enumerate()
            .map(|(i, name)| pill(("issue-label", i), name, IconName::X, "Remove the label"))
            .collect();
        let row = h_flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .children(applied)
            .child(
                Button::new("issue-add-label")
                    .xsmall()
                    .ghost()
                    .icon(IconName::Plus)
                    .label("Label")
                    .selected(shown.picking)
                    .tooltip(if shown.picking {
                        "Hide the labels to add"
                    } else {
                        "Add a label"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_label_picker(cx))),
            );
        let others: Vec<&String> = shown
            .repo_labels
            .iter()
            .map(|(_, name)| name)
            .filter(|name| !issue.labels.contains(name))
            .collect();
        let picker = shown.picking.then(|| {
            h_flex()
                .flex_wrap()
                .gap_1()
                .children(others.iter().enumerate().map(|(i, name)| {
                    pill(
                        ("issue-pick-label", i),
                        name,
                        IconName::Plus,
                        "Add the label",
                    )
                }))
                .when(others.is_empty(), |d| {
                    d.child(div().text_xs().text_color(muted).child("no other labels"))
                })
        });
        v_flex()
            .gap_1()
            .child(row)
            .children(picker)
            .into_any_element()
    }
}

/// The local day of an RFC 3339 time: `2026-12-12`.
pub(crate) fn date(at: &str) -> String {
    date_in(at, &jiff::tz::TimeZone::system())
}

/// The day of an RFC 3339 time in `tz`; its first ten characters when it is not one.
fn date_in(at: &str, tz: &jiff::tz::TimeZone) -> String {
    match at.parse::<jiff::Timestamp>() {
        Ok(time) => time.to_zoned_datetime(tz.clone()).date().to_string(),
        Err(_) => at.get(..10).unwrap_or(at).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::{Offset, TimeZone};

    #[test]
    fn dates_are_local() {
        let at = "2026-12-17T03:00:00Z";
        assert_eq!(date_in(at, &TimeZone::UTC), "2026-12-17");
        let west = TimeZone::fixed(Offset::constant(-8));
        assert_eq!(date_in(at, &west), "2026-12-16", "the evening before");
        assert_eq!(date_in("2026-12-17", &west), "2026-12-17");
    }
}
