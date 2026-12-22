//! Opening an issue (REVIEW-1): a form in the list panel with its title, description, and
//! labels, filled from one of the repository's templates when it has some.

use std::path::{Path, PathBuf};

use detente_core::git::Repo;
use detente_core::github::{IssueTarget, Repository};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Input, InputEvent, InputState, TextareaState};
use gpui::component::{ActiveTheme, Disableable, Sizable, StyledExt, h_flex, v_flex};
use gpui::{AnyElement, App, Context, Entity, Window, div, prelude::*};

use crate::diff::GitHub;
use crate::new_pull::differs;
use crate::picker::{self, Pick, Picking};
use crate::workspace::Workspace;

/// An issue being written for a work tree's repository.
pub struct NewIssueForm {
    /// The repository, once read.
    pub repository: Option<Repository>,
    /// What GitHub says of it, once read.
    pub target: Option<IssueTarget>,
    pub title: Entity<InputState>,
    pub body: Entity<TextareaState>,
    /// The labels chosen, as (node id, name).
    pub labels: Vec<(String, String)>,
    /// The list of labels, while it is open.
    picking: Option<Picking>,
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
            labels: Vec::new(),
            picking: None,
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
    /// written; `replace` is the answer to having been asked.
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

    /// Lists the labels the new issue can have, or hides the list.
    pub fn pick_for_new_issue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, form)) = self.new_issue_shown() else {
            return;
        };
        cx.notify();
        if form.picking.take().is_some() || form.sending || form.repository.is_none() {
            return;
        }
        let ask = Self::read_new_issue_picker;
        form.picking = Some(Picking::new(Pick::Label, ask, window, cx));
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

    /// Adds `label`, a (node id, name), to what the new issue gets, or takes it back.
    fn choose_for_new_issue(&mut self, label: (String, String), add: bool, cx: &mut Context<Self>) {
        let Some((_, form)) = self.new_issue_shown() else {
            return;
        };
        if form.sending {
            return;
        }
        form.labels.retain(|(id, _)| *id != label.0);
        if add {
            form.labels.push(label);
        }
        cx.notify();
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
        let title = form.title.read(cx).value().trim().to_owned();
        let body = form.body.read(cx).value().trim().to_owned();
        if title.is_empty() {
            form.error = Some("it needs a title".into());
            cx.notify();
            return;
        }
        form.sending = true;
        form.error = None;
        form.picking = None;
        form.replacing = None;
        let labels: Vec<String> = form.labels.iter().map(|(id, _)| id.clone()).collect();
        let created = crate::busy::spawn("Opening the issue...", cx, async move {
            connect.0(&host)?.create_issue(&repository, &title, &body, &labels)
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
                if let Some(form) = self.new_issues.get_mut(root) {
                    form.sending = false;
                    form.error = Some(error);
                }
                return;
            }
        };
        self.new_issues.remove(root);
        self.reread_lists(cx);
        let list = self.pull_list.as_mut();
        let waiting = list.filter(|l| l.writing_issue && l.repo.root() == root);
        let Some(list) = waiting else {
            self.tell(format!("Opened issue #{number}."), cx);
            return;
        };
        list.writing_issue = false;
        self.run_item_search(window, cx);
        self.open_issue(number, window, cx);
    }

    /// The form, drawn in the list panel.
    pub(crate) fn new_issue_panel(&self, root: &Path, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger, warning) = (theme.muted_foreground, theme.danger, theme.warning);
        let Some(form) = self.new_issues.get(root) else {
            return div().into_any_element();
        };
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
                Button::new("new-issue-refresh")
                    .ghost()
                    .xsmall()
                    .icon(IconName::RefreshCw)
                    .loading(form.loading)
                    .tooltip("Read the templates again")
                    .on_click(cx.listener(|this, _, _, cx| this.read_new_issue(cx))),
            );
        let heading = match &form.repository {
            Some(repository) => format!("New issue on {repository}"),
            None => "New issue".into(),
        };
        let templates = form.target.as_ref().map_or(&[][..], |t| &t.templates[..]);
        let buttons = templates.iter().enumerate().map(|(i, template)| {
            let button = Button::new(("new-issue-template", i))
                .outline()
                .xsmall()
                .label(template.name.clone())
                .disabled(form.sending)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.use_issue_template(i, false, window, cx)
                }));
            div()
                .debug_selector(move || format!("new-issue-template-{i}"))
                .child(button)
        });
        let choose = (!templates.is_empty()).then(|| {
            h_flex()
                .flex_wrap()
                .gap_1()
                .children(buttons.collect::<Vec<_>>())
        });
        let asked = form.replacing.and_then(|at| {
            let name = templates.get(at)?.name.clone();
            let replace = Button::new("new-issue-replace")
                .xsmall()
                .label("Replace")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.use_issue_template(at, true, window, cx)
                }));
            let keep = Button::new("new-issue-keep")
                .xsmall()
                .ghost()
                .label("Not yet")
                .on_click(cx.listener(|this, _, _, cx| this.keep_issue_text(cx)));
            Some(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .items_center()
                    .text_xs()
                    .text_color(warning)
                    .child(format!("Replace what is written with {name}?"))
                    .child(
                        div()
                            .debug_selector(|| "new-issue-replace".into())
                            .child(replace),
                    )
                    .child(keep),
            )
        });
        let pills = form.labels.iter().map(|label| {
            let id = gpui::SharedString::from(format!("unpick-{}", label.0));
            let selector = id.to_string();
            let label = label.clone();
            picker::pill(id, &label.1, IconName::X, "Take it back", cx)
                .debug_selector(move || selector)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.choose_for_new_issue(label.clone(), false, cx)
                }))
        });
        let pills: Vec<_> = pills.collect();
        let add = picker::add_button(
            Pick::Label,
            form.picking.is_some(),
            cx,
            |this, window, cx| this.pick_for_new_issue(window, cx),
        );
        let list = form.picking.as_ref().map(|picking| {
            let applied = |id: &str, _: &str| form.labels.iter().any(|(c, _)| c == id);
            picking.list(applied, cx, |this: &mut Self, label, _, cx| {
                this.choose_for_new_issue(label, true, cx)
            })
        });
        let labels = form.repository.is_some().then(|| {
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_1()
                        .items_center()
                        .child(div().text_xs().text_color(muted).child("Labels"))
                        .children(pills)
                        .child(add),
                )
                .children(list)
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
            .children(asked)
            .child(Input::new(&form.title).disabled(form.sending))
            .child(
                crate::comments::markdown_box("new-issue", &form.body, page).disabled(form.sending),
            )
            .children(labels)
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
                (form.error.clone()).map(|error| div().text_xs().text_color(danger).child(error)),
            )
            .into_any_element()
    }
}
