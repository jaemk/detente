//! What a comment on GitHub shows and offers wherever it is drawn, in a pull request or an issue
//! (REVIEW-4): its reactions, and buttons to react, edit, hide, and delete it.

use detente_core::github::{
    self, CommentKind, Event, HIDE_REASONS, Hiding, REACTIONS, Reaction, Repository, ReviewComment,
    TimelineItem, reaction_emoji,
};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Textarea, TextareaState};
use gpui::component::native_menu::NativeMenu;
use gpui::component::tooltip::Tooltip;
use gpui::component::{ActiveTheme, Disableable, Icon, Selectable, Sizable, h_flex, v_flex};
use gpui::{
    AnyElement, App, ClickEvent, ClipboardItem, Context, ElementId, Entity, IntoElement,
    MouseButton, Pixels, Render, RenderOnce, ScrollHandle, Task, Window, div, prelude::*, px,
};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::chrome::Answers as _;
use crate::diff::GitHub;
use crate::{CopyText, QuoteInNewIssue};

/// The comment a link led to: it is marked, and brought up, where it stays until the user scrolls.
#[derive(Clone)]
pub(crate) struct LedTo {
    /// Its node id.
    id: String,
    held: Rc<Cell<Held>>,
}

impl LedTo {
    /// The one of `items` that `comment` names ([`detente_core::links::Link::comment`]).
    pub fn find(items: &[TimelineItem], comment: &str) -> Option<LedTo> {
        let mut said = items.iter().filter_map(TimelineItem::said);
        let (id, _) = said.find(|(_, url)| detente_core::links::is_of_comment(url, comment))?;
        Some(LedTo {
            id: id.to_owned(),
            held: Rc::new(Cell::new(Held::Wanted)),
        })
    }

    /// Whether `item` is the comment of `to`.
    pub fn is(to: Option<&LedTo>, item: &TimelineItem) -> bool {
        to.is_some_and(|to| item.said().is_some_and(|(id, _)| id == to.id))
    }

    /// `card`, marked when it shows the comment `item`, and held at the top of what `scroll`
    /// scrolls.
    pub fn mark<E: Styled + ParentElement>(
        to: Option<&LedTo>,
        item: &TimelineItem,
        card: E,
        scroll: &ScrollHandle,
        cx: &App,
    ) -> E {
        let Some(to) = to.filter(|to| LedTo::is(Some(to), item)) else {
            return card;
        };
        let (held, scroll) = (to.held.clone(), scroll.clone());
        let bring_up = gpui::canvas(
            move |card, window, cx| {
                let (mut offset, end) = (scroll.offset(), -scroll.max_offset().y);
                match held.get() {
                    Held::Let => return,
                    // At the end of what got shorter, it was not the user who scrolled.
                    Held::At(at) if at != offset.y && !(offset.y <= end && at < end) => {
                        return held.set(Held::Let);
                    }
                    Held::Wanted | Held::At(_) => {}
                }
                // The bounds scrolled in are this frame's: they are set before what they hold.
                let top = offset.y + scroll.bounds().top() + px(8.) - card.top();
                let top = top.max(end).min(px(0.));
                held.set(Held::At(top));
                if top != offset.y {
                    offset.y = top;
                    scroll.set_offset(offset);
                    // Asked for while drawing, it would not be drawn again.
                    window.defer(cx, |window, _| window.refresh());
                }
            },
            |_, _, _, _| {},
        )
        .size_full();
        card.relative().border_color(cx.theme().ring).child(
            div()
                .debug_selector(|| "comment-led-to".into())
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(bring_up),
        )
    }
}

/// Whether a comment is kept at the top while what is above it is read and changes its height.
#[derive(Clone, Copy, PartialEq)]
enum Held {
    /// It was not drawn yet.
    Wanted,
    /// It is, by scrolling to this offset.
    At(Pixels),
    /// The user scrolled since.
    Let,
}

/// A comment found by node id.
pub(crate) struct Found<'a> {
    pub kind: CommentKind,
    pub body: &'a mut String,
    pub reactions: &'a mut Vec<Reaction>,
    pub can_edit: bool,
    pub can_delete: bool,
    /// `None` for a description, which cannot be hidden.
    pub hiding: Option<&'a mut Hiding>,
}

impl Found<'_> {
    /// Hides it as GitHub did for `reason`, one of [`HIDE_REASONS`]' names, or shows it again.
    pub fn hide(self, reason: Option<&str>) {
        if let Some(hiding) = self.hiding {
            let reads = |name: &str| name.to_lowercase().replace('_', "-");
            hiding.hidden = reason.map(reads);
        }
    }
}

/// What of a comment its footer needs.
pub(crate) struct Said<'a> {
    pub id: &'a str,
    pub can_edit: bool,
    pub can_delete: bool,
    pub hiding: &'a Hiding,
    pub reactions: &'a [Reaction],
}

impl<'a> From<&'a ReviewComment> for Said<'a> {
    fn from(comment: &'a ReviewComment) -> Self {
        Said {
            id: &comment.id,
            can_edit: comment.can_edit,
            can_delete: comment.can_delete,
            hiding: &comment.hiding,
            reactions: &comment.reactions,
        }
    }
}

impl<'a> Said<'a> {
    /// What of the comment or the submitted review `item` its footer needs. GitHub deletes no
    /// submitted review.
    pub fn of(item: &'a TimelineItem) -> Option<Self> {
        match &item.event {
            Event::Comment {
                id,
                can_edit,
                can_delete,
                hiding,
                reactions,
                ..
            } => Some(Said {
                id,
                can_edit: *can_edit,
                can_delete: *can_delete,
                hiding,
                reactions,
            }),
            Event::Review {
                id,
                can_edit,
                hiding,
                reactions,
                ..
            } => Some(Said {
                id,
                can_edit: *can_edit,
                can_delete: false,
                hiding,
                reactions,
            }),
            _ => None,
        }
    }
}

/// The top-level comment, or the submitted review, `id` among `items`.
pub(crate) fn find<'a>(items: &'a mut [TimelineItem], id: &str) -> Option<Found<'a>> {
    items.iter_mut().find_map(|item| match &mut item.event {
        Event::Comment {
            id: comment,
            body,
            reactions,
            can_edit,
            can_delete,
            hiding,
            ..
        } if comment == id => Some(Found {
            kind: CommentKind::Issue,
            can_edit: *can_edit,
            can_delete: *can_delete,
            hiding: Some(hiding),
            body,
            reactions,
        }),
        Event::Review {
            id: review,
            body,
            can_edit,
            hiding,
            reactions,
            ..
        } if review == id => Some(Found {
            kind: CommentKind::Summary,
            can_edit: *can_edit,
            can_delete: false,
            hiding: Some(hiding),
            body,
            reactions,
        }),
        _ => None,
    })
}

/// Adds the viewer's reaction `content` to `reactions`, or takes it away, keeping them in
/// [`REACTIONS`]' order and leaving out kinds no one has.
pub(crate) fn flip(reactions: &mut Vec<Reaction>, content: &str, add: bool) {
    match reactions.iter().position(|r| r.content == content) {
        Some(i) => {
            let reaction = &mut reactions[i];
            if reaction.viewer == add {
                return;
            }
            reaction.viewer = add;
            if add {
                reaction.count += 1;
            } else {
                reaction.count = reaction.count.saturating_sub(1);
            }
            if reaction.count == 0 {
                reactions.remove(i);
            }
        }
        None if add => {
            reactions.push(Reaction {
                content: content.to_owned(),
                count: 1,
                viewer: true,
            });
            let order = |r: &Reaction| REACTIONS.iter().position(|(name, _)| *name == r.content);
            reactions.sort_by_key(order);
        }
        None => {}
    }
}

/// `text`, what a comment box holds, with `body` quoted after it (each line after `> `), then
/// a blank line.
pub(crate) fn quoting(text: &str, body: &str) -> String {
    let quoted: String = body
        .trim_end()
        .lines()
        .map(|line| {
            if line.is_empty() {
                ">\n".to_owned()
            } else {
                format!("> {line}\n")
            }
        })
        .collect();
    let gap = if text.is_empty() || text.ends_with("\n\n") {
        ""
    } else if text.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    format!("{text}{gap}{quoted}\n")
}

/// Puts `text` after what the comment box `state` holds.
pub(crate) fn add(state: &Entity<TextareaState>, text: &str, window: &mut Window, cx: &mut App) {
    let written = state.read(cx).value().trim_end().to_owned();
    let gap = if written.is_empty() { "" } else { "\n\n" };
    fill(state, format!("{written}{gap}{text}"), window, cx);
}

/// Puts `text` in the comment box `state` with the cursor after it, where one writes on.
pub(crate) fn fill(state: &Entity<TextareaState>, text: String, window: &mut Window, cx: &mut App) {
    state.update(cx, |state, cx| {
        let end = text.len();
        state.set_value(text, window, cx);
        state.set_selected_range(end..end, cx);
        // A box scrolls by the lines it last drew: again once it has drawn these.
        cx.on_next_frame(window, |_, window, cx| {
            cx.on_next_frame(window, |state, _, cx| {
                let end = state.value().len();
                if state.cursor() == end {
                    state.set_selected_range(end..end, cx);
                }
            });
        });
    });
}

/// What `text` still holds once `sent`, which it was sent as, is taken from its start: what was
/// typed after it meanwhile. `None` when it does not start with that, and is something else.
pub(crate) fn typed_since<'a>(text: &'a str, sent: &str) -> Option<&'a str> {
    (text.trim_start().strip_prefix(sent)).map(str::trim_start)
}

/// Takes `sent`, which GitHub has now, out of the text box `state` ([`typed_since`]), so that it
/// is not sent again with what was typed meanwhile. Whether the box is empty now.
pub(crate) fn take_sent(
    state: &Entity<TextareaState>,
    sent: &str,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let text = state.read(cx).value();
    let Some(rest) = typed_since(&text, sent) else {
        return false;
    };
    let empty = rest.is_empty();
    if rest.len() < text.len() {
        fill(state, rest.to_owned(), window, cx);
    }
    empty
}

/// The review or comment `item` of `repository` as an issue for the work tree at `root` quotes it;
/// `None` when it says nothing, or was not sent yet.
pub(crate) fn quoted(
    root: &Path,
    repository: Option<&Repository>,
    item: &TimelineItem,
) -> Option<QuoteInNewIssue> {
    let ((_, url), body) = (item.said()?, item.body()?);
    (!url.is_empty()).then(|| QuoteInNewIssue {
        root: root.to_path_buf(),
        repository: repository.cloned(),
        author: item.actor.clone(),
        url: url.to_owned(),
        body: body.to_owned(),
    })
}

/// `card` with the right-click menu of the `comment` it shows: Copy Link, and New Issue from This
/// Comment.
pub(crate) fn with_menu<E: InteractiveElement>(card: E, comment: Option<QuoteInNewIssue>) -> E {
    let Some(comment) = comment else {
        return card;
    };
    card.on_mouse_down(MouseButton::Right, move |event, window, cx| {
        let text = comment.url.clone();
        NativeMenu::new()
            .menu("Copy Link", Box::new(CopyText { text }))
            .menu("New Issue from This Comment", Box::new(comment.clone()))
            .show(event.position, window, cx);
        // What it is drawn on has another menu.
        cx.stop_propagation();
    })
}

/// Copies the web address of `comment`, and gives what was done.
pub(crate) fn copy_link(comment: &QuoteInNewIssue, cx: &mut App) -> String {
    cx.write_to_clipboard(ClipboardItem::new_string(comment.url.clone()));
    let author = comment.author.as_deref().unwrap_or("ghost");
    format!("copied the link to what {author} wrote")
}

/// What the buttons on a comment ask for, naming it by node id.
#[derive(Clone)]
pub(crate) enum Act {
    /// Open the box editing it.
    Edit(String),
    /// Close the box.
    CancelEdit,
    /// Send the box's text.
    SaveEdit,
    /// Ask to confirm deleting it, or with `None` stop asking.
    AskDelete(Option<String>),
    Delete(String),
    /// List why to hide it, or close the list.
    AskHide(String),
    /// Hide it for the reason, one of [`HIDE_REASONS`]' names, or show it again.
    Hide(String, Option<&'static str>),
    /// Open the reactions to choose from, or close them.
    Pick(String),
    /// Add the user's reaction of this name, or take it away.
    React(String, String),
}

/// A view that shows comments and does what their buttons ask.
pub(crate) trait Comments: Sized + 'static {
    /// Does `act`, asked in the conversation or issue panel when `panel`, else under a diff's
    /// lines.
    fn act(&mut self, act: Act, panel: bool, window: &mut Window, cx: &mut Context<Self>);
}

/// A Markdown box with a Write and a Preview side (REVIEW-5), which draws its text as comments
/// are drawn. It is written in again once it is emptied, as sending does, or goes away. While
/// written in it completes `@name` and `#number` ([`crate::complete`]).
#[derive(IntoElement)]
pub(crate) struct MarkdownBox {
    /// Names its two buttons: `write-{name}` and `preview-{name}`.
    name: &'static str,
    state: Entity<TextareaState>,
    /// The URL of the pull request or issue it is on, which `#N` in the preview links from.
    page: String,
    disabled: bool,
}

pub(crate) fn markdown_box(
    name: &'static str,
    state: &Entity<TextareaState>,
    page: impl Into<String>,
) -> MarkdownBox {
    MarkdownBox {
        name,
        state: state.clone(),
        page: page.into(),
        disabled: false,
    }
}

impl MarkdownBox {
    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for MarkdownBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.state.entity_id();
        let key = ElementId::Name(format!("markdown-{id}").into());
        let previewing = window.use_keyed_state(key, cx, |_, _| false);
        let text = self.state.read(cx).value();
        let blank = text.trim().is_empty();
        if blank && *previewing.read(cx) {
            previewing.update(cx, |previewing, _| *previewing = false);
        }
        let shown = *previewing.read(cx);
        let side = |preview: bool, what: &'static str, label: &'static str| {
            let (previewing, state) = (previewing.clone(), self.state.clone());
            let button = Button::new(ElementId::Name(format!("{what}-{id}").into()))
                .ghost()
                .xsmall()
                .label(label)
                .selected(shown == preview)
                .disabled(preview && blank)
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    previewing.update(cx, |previewing, cx| {
                        *previewing = preview;
                        cx.notify();
                    });
                    if !preview {
                        state.update(cx, |state, cx| state.focus(window, cx));
                    }
                });
            let name = self.name;
            div()
                .debug_selector(move || format!("{what}-{name}"))
                .child(button)
        };
        let writing = !shown && !self.disabled;
        let replies = window.use_keyed_state(
            ElementId::Name(format!("replies-{id}").into()),
            cx,
            |_, _| crate::replies::Replies::default(),
        );
        let host = crate::complete::place(&self.page).map(|(repository, _)| repository.host);
        let (offer, saved) = match host.filter(|_| writing) {
            Some(host) => crate::replies::offered(&replies, host, self.name, &self.state, cx),
            None => (None, None),
        };
        let sides = h_flex()
            .gap_1()
            .child(side(false, "write", "Write"))
            .child(side(true, "preview", "Preview"))
            .child(div().flex_1())
            .children(offer);
        let body = if shown {
            let name = self.name;
            let markdown = ElementId::Name(format!("previewed-{id}").into());
            div()
                .debug_selector(move || format!("previewed-{name}"))
                .px_2()
                .py_1()
                .min_h_12()
                .border_1()
                .border_color(cx.theme().border)
                .rounded_md()
                .child(crate::markdown::github(markdown, &text, &self.page))
                .into_any_element()
        } else {
            Textarea::new(&self.state)
                .disabled(self.disabled)
                .into_any_element()
        };
        let body = crate::complete::completing(
            body,
            self.name,
            &self.state,
            &self.page,
            writing,
            window,
            cx,
        );
        (v_flex().gap_1().child(sides).children(saved)).child(body)
    }
}

/// The GitHub host that comments are on.
#[derive(Clone)]
pub(crate) enum Host {
    Named(String),
    /// The one of the work tree at this path, which takes a `git` to tell.
    Of(PathBuf),
}

/// Who left a reaction, as its tooltip says it. It asks GitHub when it is made, which is once the
/// mouse rests on the reaction.
struct Reactors {
    /// The reaction's name, e.g. `thumbs up`.
    name: String,
    /// Who, or why that could not be read; `None` until then.
    who: Option<Result<String, String>>,
    /// Dropped with the tooltip, so that nothing is read for one that closed.
    _reading: Task<()>,
}

impl Reactors {
    fn new(host: Host, id: String, content: String, cx: &mut Context<Self>) -> Self {
        let connect = cx.default_global::<GitHub>().clone();
        let name = content.replace('_', " ");
        let read = cx.background_spawn(async move {
            let host = match host {
                Host::Named(host) => host,
                Host::Of(root) => github::repo_host(&root)?,
            };
            connect.0(&host)?.who_reacted(&id, &content)
        });
        let reading = cx.spawn(async move |this, cx| {
            let who = read.await;
            let _ = this.update(cx, |this: &mut Self, cx| {
                this.who = Some(who);
                cx.notify();
            });
        });
        Reactors {
            name,
            who: None,
            _reading: reading,
        }
    }
}

impl Render for Reactors {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let name = &self.name;
        let said = match &self.who {
            None => format!("{name}: ..."),
            Some(Ok(who)) => format!("{name}: {who}"),
            Some(Err(error)) => format!("{name}: could not read who: {error}"),
        };
        let named = said.clone();
        div()
            .debug_selector(move || named.clone())
            .max_w(px(320.))
            .child(said)
    }
}

/// What is open on a view's comments, each by the comment's node id.
pub(crate) struct Open<'a> {
    /// The host the comments are on.
    pub host: Host,
    /// The URL of the pull request or issue they are on.
    pub page: &'a str,
    /// The comment being edited, and whether its box is in the conversation or issue panel.
    pub editing: Option<(&'a str, bool)>,
    /// The box it is edited in.
    pub edit: &'a Entity<TextareaState>,
    /// Whether the box's text is being sent.
    pub saving: bool,
    /// The comment asked about deleting.
    pub deleting: Option<&'a str>,
    /// The comment whose reactions to choose from are listed.
    pub reacting: Option<&'a str>,
    /// The comment whose reasons to hide it are listed.
    pub hiding: Option<&'a str>,
}

/// The body of a comment hidden on GitHub: why it is, until the user shows it here.
#[derive(IntoElement)]
struct Hidden {
    id: String,
    panel: bool,
    why: String,
    body: AnyElement,
}

impl RenderOnce for Hidden {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let place = if self.panel { "panel" } else { "lines" };
        let name = format!("hidden-{place}-{}", self.id);
        let shown = window.use_keyed_state(ElementId::Name(name.clone().into()), cx, |_, _| false);
        let open = *shown.read(cx);
        let toggle = Button::new(ElementId::Name(format!("show-{name}").into()))
            .ghost()
            .xsmall()
            .label(if open { "Fold" } else { "Show" })
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                shown.update(cx, |shown, cx| {
                    *shown = !*shown;
                    cx.notify();
                });
            });
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_1()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("Hidden: {}", self.why.replace('-', " ")))
                    .child(
                        div()
                            .debug_selector(move || format!("show-{name}"))
                            .child(toggle),
                    ),
            )
            .children(open.then_some(self.body))
    }
}

/// A click on a comment's button: it does `act`, and goes no further.
fn on_click<V: Comments>(
    act: Act,
    panel: bool,
    cx: &Context<V>,
) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |this, _: &ClickEvent, window, cx| {
        cx.stop_propagation();
        this.act(act.clone(), panel, window, cx);
    })
}

/// Comment `id`'s body: `body`, folded when it is `hidden` (why), or the box editing it while
/// that is open here, with `extra` beside its buttons.
pub(crate) fn body<V: Comments>(
    open: &Open,
    id: &str,
    panel: bool,
    body: AnyElement,
    hidden: Option<&str>,
    extra: Option<Button>,
    cx: &Context<V>,
) -> AnyElement {
    if open.editing != Some((id, panel)) {
        let Some(why) = hidden else {
            return body;
        };
        let (id, why) = (id.to_owned(), why.to_owned());
        let folded = Hidden {
            id,
            panel,
            why,
            body,
        };
        return folded.into_any_element();
    }
    let save = Button::new("save-edit")
        .primary()
        .small()
        .label(if open.saving { "Saving..." } else { "Save" })
        .loading(open.saving)
        .disabled(open.saving)
        .on_click(on_click(Act::SaveEdit, panel, cx));
    let cancel = Button::new("cancel-edit")
        .ghost()
        .small()
        .label("Cancel")
        .on_click(on_click(Act::CancelEdit, panel, cx));
    v_flex()
        .gap_2()
        .child(markdown_box("edit", open.edit, open.page))
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(save)
                .child(cancel)
                .children(extra)
                .child(crate::chrome::send_hint(cx)),
        )
        .into_any_element()
}

/// Comment `said`'s reactions, each a button adding the user's or taking it away, with buttons
/// to react and, as GitHub allows, to edit, hide, and delete it, then those of `extra`.
pub(crate) fn footer<V: Comments>(
    open: &Open,
    said: &Said,
    panel: bool,
    extra: impl IntoIterator<Item = Button>,
    cx: &Context<V>,
) -> AnyElement {
    let Said {
        id,
        can_edit,
        can_delete,
        hiding,
        reactions,
    } = *said;
    let name = |what: &str| ElementId::Name(format!("{what}-{id}").into());
    let react = |content: &str| {
        let act = Act::React(id.to_owned(), content.to_owned());
        on_click(act, panel, cx)
    };
    let chips: Vec<_> = reactions
        .iter()
        .map(|r| {
            let named = format!("reaction-{}-{id}", r.content);
            let chip = Button::new(name(&format!("reaction-{}", r.content)))
                .ghost()
                .xsmall()
                .selected(r.viewer)
                .label(format!("{} {}", reaction_emoji(&r.content), r.count))
                .accessibility_label(format!("{} {}", r.content.replace('_', " "), r.count))
                .on_click(react(&r.content));
            // The button itself takes a tooltip of fixed text only.
            let (host, id, content) = (open.host.clone(), id.to_owned(), r.content.clone());
            div()
                .id(name(&format!("reactors-{}", r.content)))
                .debug_selector(move || named.clone())
                .child(chip)
                .tooltip(move |window, cx| {
                    let (host, id, content) = (host.clone(), id.clone(), content.clone());
                    let who = cx.new(|cx| Reactors::new(host, id, content, cx));
                    Tooltip::element(move |_, _| who.clone()).build(window, cx)
                })
        })
        .collect();
    let sent = detente_core::outbox::waiting_id(id).is_none();
    let more = Button::new(name("react"))
        .ghost()
        .xsmall()
        .icon(Icon::empty().path(crate::assets::SMILE_PLUS))
        .tooltip("Add a reaction")
        .on_click(on_click(Act::Pick(id.to_owned()), panel, cx));
    let editing = open.editing.is_some_and(|(e, _)| e == id);
    let edit = (can_edit && !editing).then(|| {
        Button::new(name("edit"))
            .ghost()
            .xsmall()
            .icon(IconName::Pencil)
            .label("Edit")
            .on_click(on_click(Act::Edit(id.to_owned()), panel, cx))
    });
    let confirming = open.deleting == Some(id);
    let delete = can_delete.then(|| {
        let act = if confirming {
            Act::Delete(id.to_owned())
        } else {
            Act::AskDelete(Some(id.to_owned()))
        };
        let named = format!("delete-{id}");
        let button = Button::new(name("delete"))
            .debug_selector(move || named.clone())
            .ghost()
            .xsmall()
            .label(if confirming { "Delete it" } else { "Delete" })
            .on_answer(on_click(act, panel, cx));
        if confirming { button.danger() } else { button }
    });
    let keep = confirming.then(|| {
        Button::new(name("keep"))
            .ghost()
            .xsmall()
            .label("Keep it")
            .on_click(on_click(Act::AskDelete(None), panel, cx))
    });
    let hides = open.hiding == Some(id);
    let hide = (hiding.allowed && sent).then(|| {
        let (label, act) = match hiding.hidden {
            Some(_) => ("Unhide", Act::Hide(id.to_owned(), None)),
            None => ("Hide", Act::AskHide(id.to_owned())),
        };
        let named = format!("hide-{id}");
        Button::new(name("hide"))
            .ghost()
            .xsmall()
            .label(label)
            .selected(hides)
            .debug_selector(move || named.clone())
            .on_click(on_click(act, panel, cx))
    });
    let reasons = (hides && hiding.hidden.is_none()).then(|| {
        h_flex()
            .flex_wrap()
            .gap_1()
            .text_xs()
            .child("Hide it for everyone as")
            .children(HIDE_REASONS.iter().map(|(reason, label)| {
                let act = Act::Hide(id.to_owned(), Some(reason));
                let named = format!("hide-{reason}");
                Button::new(name(&named))
                    .ghost()
                    .xsmall()
                    .label(*label)
                    .debug_selector(move || named.clone())
                    .on_click(on_click(act, panel, cx))
            }))
    });
    let picker = (open.reacting == Some(id)).then(|| {
        h_flex()
            .flex_wrap()
            .gap_1()
            .children(REACTIONS.iter().map(|(content, emoji)| {
                Button::new(name(&format!("pick-{content}")))
                    .ghost()
                    .xsmall()
                    .label(*emoji)
                    .tooltip(content.replace('_', " "))
                    .on_click(react(content))
            }))
    });
    v_flex()
        .gap_1()
        .child(
            h_flex()
                .flex_wrap()
                .gap_1()
                .items_center()
                .children(chips)
                .children(sent.then_some(more))
                .children(edit)
                .children(hide)
                .children(delete)
                .children(keep)
                .children(extra),
        )
        .children(picker)
        .children(reasons)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_typed_after_what_was_sent_is_left() {
        let left = |text| typed_since(text, "First.");
        assert_eq!(left("First.\n"), Some(""));
        assert_eq!(left("First.Second "), Some("Second "));
        assert_eq!(left("\nFirst.\n\nSecond."), Some("Second."));
        assert_eq!(left("Second."), None);
        assert_eq!(
            typed_since("Typed", ""),
            Some("Typed"),
            "a review with no text"
        );
    }

    fn reaction(content: &str, count: u64, viewer: bool) -> Reaction {
        Reaction {
            content: content.into(),
            count,
            viewer,
        }
    }

    #[test]
    fn reactions_flip_in_order_and_go_at_zero() {
        let mut reactions = vec![reaction("heart", 1, false)];
        flip(&mut reactions, "thumbs_up", true);
        assert_eq!(
            reactions,
            [reaction("thumbs_up", 1, true), reaction("heart", 1, false)]
        );
        flip(&mut reactions, "heart", true);
        assert_eq!(reactions[1], reaction("heart", 2, true));
        flip(&mut reactions, "heart", true);
        assert_eq!(reactions[1], reaction("heart", 2, true), "already had it");
        flip(&mut reactions, "thumbs_up", false);
        assert_eq!(reactions, [reaction("heart", 2, true)]);
        flip(&mut reactions, "eyes", false);
        assert_eq!(reactions, [reaction("heart", 2, true)], "never had it");
    }
}
