//! Opening an issue (REVIEW-1): a form in the list panel with its title, description, labels,
//! and assignees, filled from one of the repository's templates when it has some.

use std::path::{Path, PathBuf};

use detente_core::git::Repo;
use detente_core::github::{IssueTarget, IssueTemplate, Label, NewIssue, Person, Repository};
use detente_core::outbox;
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Input, InputEvent, InputState, TextareaState};
use gpui::component::{ActiveTheme, Disableable, Sizable, StyledExt, h_flex, v_flex};
use gpui::{AnyElement, App, Context, Entity, Window, div, prelude::*};

use crate::QuoteInNewIssue;
use crate::diff::GitHub;
use crate::new_pull::differs;
use crate::picker::{self, Choice, Choose, Chosen, Pick, Picking, Toggle};
use crate::sign_in;
use crate::templates::Start;
use crate::workspace::Workspace;

/// An issue being written for a work tree's repository.
pub struct NewIssueForm {
    /// The repository, once read.
    pub repository: Option<Repository>,
    /// What GitHub says of it, once read.
    pub target: Option<IssueTarget>,
    pub title: Entity<InputState>,
    pub body: Entity<TextareaState>,
    /// The labels and assignees chosen, those of the template among them.
    pub chosen: Chosen,
    /// The list of what can be added, while it is open.
    picking: Option<Picking>,
    /// The name of the template it is written from.
    pub template: Option<String>,
    /// The title and description a template last filled in.
    filled: (String, String),
    /// The template asked about, as choosing it would replace what is written.
    pub replacing: Option<usize>,
    /// Whether the repository is being read.
    pub loading: bool,
    /// Whether the issue is being opened.
    pub sending: bool,
    /// Why the repository could not be read, or the issue not opened.
    pub error: Option<String>,
    /// Counts reads, so a read another one replaced is dropped.
    read_id: u64,
}

impl NewIssueForm {
    /// Whether the boxes hold something a template did not fill in.
    pub(crate) fn written(&self, cx: &App) -> bool {
        let (title, body) = (self.title.read(cx).value(), self.body.read(cx).value());
        differs(&title, &self.filled.0) || differs(&body, &self.filled.1)
    }

    /// The template it is written from.
    fn written_from(&self) -> Option<&IssueTemplate> {
        let name = self.template.as_ref()?;
        let mut templates = self.target.as_ref()?.templates.iter();
        templates.find(|t| t.name == *name)
    }
}

/// What GitHub does for an issue that gets `labels` and `assignees`, if anything.
fn gives(labels: &[Label], assignees: &[Person]) -> Option<String> {
    let labels: Vec<&str> = labels.iter().map(|l| &*l.name).collect();
    let assignees: Vec<&str> = assignees.iter().map(|a| &*a.login).collect();
    let labels = (!labels.is_empty()).then(|| {
        let noun = if labels.len() == 1 { "label" } else { "labels" };
        format!("adds the {noun} {}", labels.join(", "))
    });
    let assignees = (!assignees.is_empty()).then(|| format!("assigns {}", assignees.join(", ")));
    match (labels, assignees) {
        (Some(labels), Some(assignees)) => Some(format!("{labels} and {assignees}")),
        (labels, assignees) => labels.or(assignees),
    }
}

/// The labels and assignees an issue written from `template` gets.
fn given(template: &IssueTemplate) -> impl Iterator<Item = (Pick, Choice)> + use<> {
    let (labels, assignees) = (template.labels.clone(), template.assignees.clone());
    let labels = labels.into_iter().map(|l| (Pick::Label, l.into()));
    labels.chain((assignees.into_iter()).map(|a| (Pick::Assignee, a.into())))
}

impl Workspace {
    /// Shows the form for an issue of the listed repository (the shown view's when none is
    /// listed) in the list panel, as it was left, and reads the repository.
    pub fn start_new_issue(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.pull_list.is_none() {
            self.list_pulls(cx)?;
        }
        self.show_side_tab(crate::workspace::SideTab::PullRequests, cx);
        self.keep_issue_draft(cx);
        let list = self.pull_list.as_mut().ok_or("no issues are listed")?;
        list.issue = None;
        list.creating = false;
        list.writing_issue = true;
        let root = list.repo.root().to_path_buf();
        self.make_new_issue(&root, window, cx);
        if let Some(form) = self.new_issues.get(&root) {
            let title = form.title.clone();
            title.update(cx, |title, cx| title.focus(window, cx));
        }
        self.read_new_issue(cx);
        Ok(())
    }

    /// Shows the form for an issue of the repository a comment is of, as it was left, with the
    /// comment quoted at the end of its description over who wrote it where. Says so when issues
    /// written for its work tree are of another repository: the one a fork was made from.
    pub fn quote_in_new_issue(
        &mut self,
        comment: &QuoteInNewIssue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (comment, repo) = (comment.clone(), Repo::at(&comment.root));
        let written_for = cx.background_spawn(async move { repo.github().ok() });
        cx.spawn_in(window, async move |this, cx| {
            let written_for = written_for.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let quoted = match (&comment.repository, written_for) {
                    (Some(of), Some((_, here))) if !of.same(&here) => Err(format!(
                        "the comment is of {of}, and an issue written here is for {here}"
                    )),
                    _ => this.start_quoting(&comment, window, cx),
                };
                if let Err(error) = quoted {
                    this.tell(error, cx);
                }
            });
        })
        .detach();
    }

    /// [`Self::quote_in_new_issue`], once it is known to be for the comment's repository.
    fn start_quoting(
        &mut self,
        comment: &QuoteInNewIssue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let QuoteInNewIssue {
            root,
            repository: _,
            author,
            url,
            body,
        } = comment;
        if (self.new_issues.get(root)).is_some_and(|form| form.sending) {
            return Err("an issue is being opened".into());
        }
        let list = self.pull_list.as_ref();
        if !list.is_some_and(|list| list.repo.root() == root) {
            self.list_pulls_of(Repo::at(root), cx);
        }
        self.start_new_issue(window, cx)?;
        let form = self.new_issues.get(root).ok_or("no issue is written")?;
        let written = form.body.clone();
        let by = author.as_ref().map_or(String::new(), |by| {
            format!(" by @{}", crate::chrome::login(by))
        });
        let quoted = crate::comments::quoting(&written.read(cx).value(), body);
        let text = format!("{quoted}_Originally posted{by} in {url}_\n");
        crate::comments::fill(&written, text, window, cx);
        Ok(())
    }

    /// Makes the form for the work tree at `root`, unless there is one.
    fn make_new_issue(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_issues.contains_key(root) {
            return;
        }
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Title"));
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(6, 20)
                .placeholder("Description, in Markdown")
        });
        if let Some((left_title, left_body)) = crate::unsent::take_new_issue(root, cx) {
            title.update(cx, |state, cx| state.set_value(left_title, window, cx));
            body.update(cx, |state, cx| state.set_value(left_body, window, cx));
        }
        cx.observe(&title, |_, _, cx| cx.notify()).detach();
        cx.observe(&body, |_, _, cx| cx.notify()).detach();
        // secondary-enter in either box opens it.
        let sent = |event: &InputEvent| {
            matches!(
                event,
                InputEvent::PressEnter {
                    secondary: true,
                    ..
                }
            )
        };
        cx.subscribe_in(&title, window, move |this, _, event, window, cx| {
            if sent(event) {
                this.create_issue(window, cx);
            }
        })
        .detach();
        cx.subscribe_in(&body, window, move |this, _, event, window, cx| {
            if sent(event) {
                this.create_issue(window, cx);
            }
        })
        .detach();
        let form = NewIssueForm {
            repository: None,
            target: None,
            title,
            body,
            chosen: Chosen::default(),
            picking: None,
            template: None,
            filled: Default::default(),
            replacing: None,
            loading: false,
            sending: false,
            error: None,
            read_id: 0,
        };
        self.new_issues.insert(root.to_path_buf(), form);
    }

    /// The listed work tree's root and the form shown for it.
    fn new_issue_shown(&mut self) -> Option<(PathBuf, &mut NewIssueForm)> {
        let list = self.pull_list.as_ref().filter(|l| l.writing_issue)?;
        let root = list.repo.root().to_path_buf();
        let form = self.new_issues.get_mut(&root)?;
        Some((root, form))
    }

    /// Reads the repository and its templates again, off the UI thread.
    pub fn read_new_issue(&mut self, cx: &mut Context<Self>) {
        let connect = cx.default_global::<GitHub>().clone();
        let Some((root, form)) = self.new_issue_shown() else {
            return;
        };
        form.loading = true;
        form.error = None;
        form.replacing = None;
        form.read_id = crate::pulls::next_read();
        let read_id = form.read_id;
        let at = root.clone();
        let reading = crate::busy::read("Reading the repository...", cx, async move {
            let repo = Repo::discover(&at).map_err(|e| e.to_string())?;
            let (_, repository) = repo.github()?;
            let target = connect.0(&repository.host)?.issue_target(&repository)?;
            Ok::<_, String>((repository, target))
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                // A read another one replaced is dropped.
                let form = this.new_issues.get_mut(&root);
                let Some(form) = form.filter(|f| f.read_id == read_id) else {
                    return;
                };
                form.loading = false;
                match read {
                    Ok((repository, target)) => {
                        form.repository = Some(repository);
                        form.target = Some(target);
                    }
                    Err(error) => {
                        form.target = None;
                        form.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Fills the boxes from template `at`, asking first when that would replace what is
    /// written; `replace` is the answer to having been asked. Its labels and assignees take the
    /// place of the last one's, for a viewer who may set them.
    pub fn use_issue_template(
        &mut self,
        at: usize,
        replace: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, form)) = self.new_issue_shown() else {
            return;
        };
        let template = form.target.as_ref().and_then(|t| t.templates.get(at));
        let Some(template) = template.cloned().filter(|_| !form.sending) else {
            return;
        };
        let title = form.title.read(cx).value();
        let body = form.body.read(cx).value();
        // A template without a title keeps one that was typed.
        let typed = differs(&title, &form.filled.0);
        let keep_title = template.title.is_empty() && typed;
        let lost = differs(&body, &form.filled.1) && body.trim() != template.body.trim()
            || !keep_title && typed && title.trim() != template.title.trim();
        cx.notify();
        if lost && !replace {
            form.replacing = Some(at);
            return;
        }
        form.replacing = None;
        if form.target.as_ref().is_some_and(IssueTarget::may_triage) {
            let last = form.written_from().map(given).into_iter().flatten();
            for (of, choice) in last.collect::<Vec<_>>() {
                form.chosen.choose(of, choice, false);
            }
            for (of, choice) in given(&template) {
                form.chosen.choose(of, choice, true);
            }
        }
        form.template = Some(template.name.clone());
        form.filled = (template.title.clone(), template.body.clone());
        let (title_box, body_box) = (form.title.clone(), form.body.clone());
        if !keep_title {
            title_box.update(cx, |state, cx| {
                state.set_value(template.title, window, cx);
            });
        }
        body_box.update(cx, |state, cx| {
            state.set_value(template.body, window, cx);
        });
    }

    /// Drops the question whether to replace what is written.
    pub fn keep_issue_text(&mut self, cx: &mut Context<Self>) {
        if let Some((_, form)) = self.new_issue_shown() {
            form.replacing = None;
            cx.notify();
        }
    }

    /// Lists the labels the new issue can have (`of`) or who can be assigned to it, or hides
    /// the list when it is the one shown.
    pub fn pick_for_new_issue(&mut self, of: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, form)) = self.new_issue_shown() else {
            return;
        };
        cx.notify();
        let shown = form.picking.take().map(|picking| picking.of);
        if shown == Some(of) || form.sending || form.repository.is_none() {
            return;
        }
        let ask = Self::read_new_issue_picker;
        form.picking = Some(Picking::new(of, ask, window, cx));
        self.read_new_issue_picker(cx);
    }

    /// Reads what the form's open list offers, off the UI thread.
    fn read_new_issue_picker(&mut self, cx: &mut Context<Self>) {
        let Some((root, form)) = self.new_issue_shown() else {
            return;
        };
        let (Some(repository), Some(picking)) = (&form.repository, form.picking.as_mut()) else {
            return;
        };
        let (read_id, read) = picking.read(repository.clone(), cx);
        cx.spawn(async move |this, cx| {
            let found = read.await;
            let _ = this.update(cx, |this, cx| {
                let form = this.new_issues.get_mut(&root);
                if let Some(picking) = form.and_then(|form| form.picking.as_mut()) {
                    picking.take(read_id, found);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Adds `choice` to what the new issue gets of `of`, or takes it back.
    fn choose_for_new_issue(
        &mut self,
        of: Pick,
        choice: Choice,
        add: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, form)) = self.new_issue_shown()
            && !form.sending
        {
            form.chosen.choose(of, choice, add);
            cx.notify();
        }
    }

    /// Goes back from the form to the list, keeping what is written.
    pub fn leave_new_issue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(list) = self.pull_list.as_mut() {
            list.writing_issue = false;
        }
        self.focus_pull_list(window, cx);
        cx.notify();
    }

    /// Opens the issue as the form has it, then shows it in the list panel. A failure shows in
    /// the form, which keeps its text.
    pub fn create_issue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let connect = cx.default_global::<GitHub>().clone();
        let Some((root, form)) = self.new_issue_shown() else {
            return;
        };
        if form.sending || form.loading {
            return;
        }
        let (Some(target), Some(at)) = (form.target.as_ref(), form.repository.as_ref()) else {
            return;
        };
        let (repository, host) = (target.id.clone(), at.host.clone());
        // GitHub adds the template's labels and assignees where the viewer may not choose them.
        let template = form.template.clone().filter(|_| !target.may_triage());
        let issue = NewIssue {
            title: form.title.read(cx).value().trim().to_owned(),
            body: form.body.read(cx).value().trim().to_owned(),
            labels: form.chosen.ids(Pick::Label),
            assignees: form.chosen.ids(Pick::Assignee),
            template,
        };
        if issue.title.is_empty() {
            form.error = Some("it needs a title".into());
            cx.notify();
            return;
        }
        form.sending = true;
        form.error = None;
        form.picking = None;
        form.replacing = None;
        let created = crate::busy::change("Opening the issue...", cx, async move {
            connect.0(&host)?.create_issue(&repository, &issue)
        });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let created = created.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.issue_created(&root, created, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows the issue just opened, or why it was not.
    fn issue_created(
        &mut self,
        root: &Path,
        created: Result<u64, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let number = match created {
            Ok(number) => number,
            Err(error) => {
                let lost = outbox::lost("the issue may have been opened", &error);
                if lost.is_some() {
                    self.reread_lists(cx);
                    self.run_item_search(window, cx);
                }
                if let Some(form) = self.new_issues.get_mut(root) {
                    form.sending = false;
                    form.error = Some(lost.unwrap_or(error));
                }
                return;
            }
        };
        self.new_issues.remove(root);
        self.reread_lists(cx);
        let list = self.pull_list.as_mut();
        let waiting = list.filter(|l| l.writing_issue && l.repo.root() == root);
        let Some(list) = waiting else {
            self.tell_done(format!("Opened issue #{number}."), cx);
            return;
        };
        list.writing_issue = false;
        self.run_item_search(window, cx);
        self.open_issue(number, window, cx);
    }

    /// The form, drawn in the list panel.
    pub(crate) fn new_issue_panel(&self, root: &Path, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let Some(form) = self.new_issues.get(root) else {
            return div().into_any_element();
        };
        // GitHub's own page, which has the issue forms too, and where a repository sends some
        // questions elsewhere.
        let there = form.repository.as_ref().map(|repository| {
            let url = format!("{}/issues/new/choose", repository.url());
            let button = Button::new("new-issue-on-github")
                .ghost()
                .xsmall()
                .icon(IconName::ExternalLink)
                .tooltip("Write it on GitHub, which has the repository's issue forms too")
                .on_click(move |_, _, cx| cx.open_url(&url));
            div()
                .debug_selector(|| "new-issue-on-github".into())
                .child(button)
        });
        let header = h_flex()
            .justify_between()
            .child(
                Button::new("new-issue-back")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronLeft)
                    .label("Back")
                    .tooltip("Back to the list, keeping what is written")
                    .on_click(cx.listener(|this, _, window, cx| this.leave_new_issue(window, cx))),
            )
            .child(
                h_flex().children(there).child(
                    Button::new("new-issue-refresh")
                        .ghost()
                        .xsmall()
                        .icon(IconName::RefreshCw)
                        .loading(form.loading)
                        .tooltip("Read the templates again")
                        .on_click(cx.listener(|this, _, _, cx| this.read_new_issue(cx))),
                ),
            );
        let heading = match &form.repository {
            Some(repository) => format!("New issue on {repository}"),
            None => "New issue".into(),
        };
        let templates = form.target.as_ref().map_or(&[][..], |t| &t.templates[..]);
        let starts: Vec<Start> = (templates.iter())
            .map(|template| Start {
                name: template.name.clone().into(),
                about: template.about.clone().into(),
            })
            .collect();
        let used = templates
            .iter()
            .position(|template| form.template.as_ref() == Some(&template.name));
        let choose = crate::templates::choices(
            "new-issue",
            &starts,
            used,
            form.replacing,
            form.sending,
            (Self::use_issue_template, Self::keep_issue_text),
            cx,
        );
        let gets = form.target.as_ref().and_then(|target| {
            if !target.may_triage() {
                let template = form.written_from()?;
                let given = gives(&template.labels, &template.assignees)?;
                let given = format!("GitHub {given}.");
                let said = div().text_xs().text_color(muted).child(given);
                return Some(said.into_any_element());
            }
            let (open, viewer) = (form.picking.as_ref(), target.viewer.as_ref());
            let does: (Toggle<Self>, Choose<Self>) =
                (Self::pick_for_new_issue, Self::choose_for_new_issue);
            let kinds = [(Pick::Assignee, "Assignees"), (Pick::Label, "Labels")];
            let rows =
                kinds.map(|kind| picker::chosen_row(kind, &form.chosen, open, viewer, cx, does));
            Some(v_flex().gap_1().children(rows).into_any_element())
        });
        let ready = !form.sending && !form.loading && form.target.is_some();
        // What `#N` in the preview links from.
        let page = form
            .repository
            .as_ref()
            .map_or_else(String::new, |repository| {
                format!("{}/issues/new", repository.url())
            });
        v_flex()
            .gap_2()
            .child(header)
            .child(div().text_sm().font_semibold().child(heading))
            .children(choose)
            .child(Input::new(&form.title).disabled(form.sending))
            .child(
                crate::comments::markdown_box("new-issue", &form.body, page).disabled(form.sending),
            )
            .children(gets)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div().debug_selector(|| "new-issue-create".into()).child(
                            Button::new("new-issue-create")
                                .primary()
                                .small()
                                .label(if form.sending { "Opening..." } else { "Open" })
                                .loading(form.sending)
                                .disabled(!ready)
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.create_issue(window, cx)
                                    }),
                                ),
                        ),
                    )
                    .child(crate::chrome::send_hint(cx)),
            )
            .children(
                (form.error.as_deref())
                    .map(|error| sign_in::error_line("new-issue-sign-in", error, None, cx)),
            )
            .into_any_element()
    }
}
