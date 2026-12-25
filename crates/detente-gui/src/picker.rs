//! Choosing the labels and people of an issue or pull request: the pill that adds or removes
//! one, the list of those to add, and those chosen for one still being written.

use detente_core::github::{Label, Person, Repository};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::component::{ActiveTheme, Icon, Selectable, Sizable, h_flex, v_flex};
use gpui::{
    AnyElement, App, AppContext, Context, Div, ElementId, Entity, InteractiveElement, SharedString,
    Stateful, Subscription, Task, Window, div, prelude::*, px,
};

use crate::diff::GitHub;

/// `name` as a pill with `icon` after it and `tip` saying what a click does; the caller adds the
/// click.
pub(crate) fn pill(
    id: impl Into<ElementId>,
    name: &str,
    icon: IconName,
    tip: &'static str,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let (muted, fg, hover) = (theme.muted_foreground, theme.foreground, theme.list_hover);
    h_flex()
        .id(id)
        .gap_1()
        .px(px(6.))
        .rounded_sm()
        .text_xs()
        .bg(muted.opacity(0.15))
        .text_color(fg)
        .cursor_pointer()
        .hover(move |d| d.bg(hover))
        .child(SharedString::from(name.to_owned()))
        .child(Icon::new(icon).xsmall().text_color(muted))
        .tooltip(move |window, cx| gpui::component::tooltip::Tooltip::new(tip).build(window, cx))
}

/// A [`pill`] of a label, in its color `hex`.
pub(crate) fn label_pill(
    id: impl Into<ElementId>,
    name: &str,
    hex: &str,
    icon: IconName,
    tip: &'static str,
    cx: &App,
) -> Stateful<Div> {
    let color = crate::chrome::label_color(hex, cx);
    pill(id, name, icon, tip, cx)
        .rounded_md()
        .border_1()
        .border_color(color)
        .bg(color.opacity(0.2))
}

/// What is being added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Label,
    Assignee,
    Reviewer,
}

impl Pick {
    /// The word for one, in a button and a selector.
    pub(crate) fn word(self) -> &'static str {
        match self {
            Pick::Label => "label",
            Pick::Assignee => "assignee",
            Pick::Reviewer => "reviewer",
        }
    }
}

/// The button that lists what can be added of `of`, or hides the list while it is `open`.
pub(crate) fn add_button<V: 'static>(
    of: Pick,
    open: bool,
    cx: &Context<V>,
    click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> AnyElement {
    let word = of.word();
    let button = Button::new(SharedString::from(format!("add-{word}")))
        .xsmall()
        .ghost()
        .icon(IconName::Plus)
        .selected(open)
        .tooltip(format!("Add a {word}"))
        .on_click(cx.listener(move |this, _, window, cx| click(this, window, cx)));
    let named = div().debug_selector(move || format!("add-{word}"));
    named.child(button).into_any_element()
}

/// The button that assigns the viewer, for where nobody is assigned.
pub(crate) fn assign_yourself<V: 'static>(
    cx: &Context<V>,
    click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> AnyElement {
    let button = Button::new("assign-yourself")
        .xsmall()
        .ghost()
        .label("Assign yourself")
        .on_click(cx.listener(move |this, _, window, cx| click(this, window, cx)));
    let named = div().debug_selector(|| "assign-yourself".into());
    named.child(button).into_any_element()
}

/// The labels, assignees, and reviewers chosen for an issue or a pull request being written.
#[derive(Debug, Clone, Default)]
pub struct Chosen {
    pub labels: Vec<Choice>,
    pub assignees: Vec<Choice>,
    pub reviewers: Vec<Choice>,
}

impl Chosen {
    pub(crate) fn of(&self, of: Pick) -> &[Choice] {
        match of {
            Pick::Label => &self.labels,
            Pick::Assignee => &self.assignees,
            Pick::Reviewer => &self.reviewers,
        }
    }

    /// The node ids of those chosen of `of`.
    pub(crate) fn ids(&self, of: Pick) -> Vec<String> {
        self.of(of).iter().map(|choice| choice.id.clone()).collect()
    }

    /// Adds `choice` to what is chosen of `of`, or takes it back.
    pub(crate) fn choose(&mut self, of: Pick, choice: Choice, add: bool) {
        let chosen = match of {
            Pick::Label => &mut self.labels,
            Pick::Assignee => &mut self.assignees,
            Pick::Reviewer => &mut self.reviewers,
        };
        chosen.retain(|c| c.id != choice.id);
        if add {
            chosen.push(choice);
        }
    }
}

/// Lists what can be added of a kind in view `V`, or hides the list.
pub(crate) type Toggle<V> = fn(&mut V, Pick, &mut Window, &mut Context<V>);

/// Adds a choice to what view `V` has chosen of a kind, or takes it back.
pub(crate) type Choose<V> = fn(&mut V, Pick, Choice, bool, &mut Context<V>);

/// A row for what is `chosen` of `of`: each a pill that takes it back, the button that lists
/// those to add, and the list `open`, when it is of `of`. `viewer` is who writes it, whom it can
/// be assigned to with one click and who is not offered as its reviewer.
pub(crate) fn chosen_row<V: 'static>(
    (of, title): (Pick, &'static str),
    chosen: &Chosen,
    open: Option<&Picking>,
    viewer: Option<&Person>,
    cx: &Context<V>,
    (toggle, choose): (Toggle<V>, Choose<V>),
) -> AnyElement {
    let chosen = chosen.of(of);
    let pills = chosen.iter().map(|choice| {
        let selector = format!("unpick-{}", choice.id);
        let id = SharedString::from(selector.clone());
        let taken = choice.clone();
        choice
            .pill(id, IconName::X, "Take it back", cx)
            .debug_selector(move || selector)
            .on_click(cx.listener(move |this, _, _, cx| choose(this, of, taken.clone(), false, cx)))
    });
    let open = open.filter(|picking| picking.of == of);
    let add = add_button(of, open.is_some(), cx, move |this, window, cx| {
        toggle(this, of, window, cx)
    });
    let yourself = viewer.filter(|_| of == Pick::Assignee && chosen.is_empty());
    let yourself = yourself.map(|viewer| {
        let viewer = Choice::from(viewer.clone());
        assign_yourself(cx, move |this, _, cx| {
            choose(this, of, viewer.clone(), true, cx)
        })
    });
    let list = open.map(|picking| {
        let own = |id: &str| of == Pick::Reviewer && viewer.is_some_and(|v| v.id == id);
        let applied = |id: &str, _: &str| own(id) || chosen.iter().any(|c| c.id == id);
        picking.list(applied, cx, move |this, choice, _, cx| {
            choose(this, of, choice, true, cx)
        })
    });
    let muted = cx.theme().muted_foreground;
    let row = h_flex()
        .flex_wrap()
        .gap_1()
        .items_center()
        .child(div().text_xs().text_color(muted).child(title))
        .children(pills)
        .children(yourself)
        .child(add);
    v_flex()
        .gap_1()
        .child(row)
        .children(list)
        .into_any_element()
}

/// The list of what can be added.
pub(crate) struct Picking {
    pub(crate) of: Pick,
    /// What is typed to narrow the list.
    filter: Entity<InputState>,
    /// The repository's labels, or the users matching what is typed.
    found: Vec<Choice>,
    loading: bool,
    error: Option<String>,
    /// Counts reads, so one another replaced is dropped.
    read_id: u64,
    _typed: Subscription,
}

/// What a read of the list finds.
pub(crate) type Found = Result<Vec<Choice>, String>;

/// One that can be added: its node id, its name, and a label's color.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
}

impl Choice {
    /// It as a pill: a label's in its color.
    fn pill(
        &self,
        id: impl Into<ElementId>,
        icon: IconName,
        tip: &'static str,
        cx: &App,
    ) -> Stateful<Div> {
        match &self.color {
            Some(color) => label_pill(id, &self.name, color, icon, tip, cx),
            None => pill(id, &self.name, icon, tip, cx),
        }
    }
}

impl From<Label> for Choice {
    fn from(label: Label) -> Self {
        Choice {
            id: label.id,
            name: label.name,
            color: Some(label.color),
        }
    }
}

impl From<Person> for Choice {
    fn from(person: Person) -> Self {
        Choice {
            id: person.id,
            name: person.login,
            color: None,
        }
    }
}

impl Picking {
    /// A list of `of`, its filter box focused. `ask` runs when what is typed asks GitHub again:
    /// for users, as the labels are all read at once.
    pub(crate) fn new<V: 'static>(
        of: Pick,
        ask: fn(&mut V, &mut Context<V>),
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        let typed = cx.subscribe_in(&filter, window, move |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if of != Pick::Label {
                    ask(this, cx);
                }
                cx.notify();
            }
        });
        filter.update(cx, |state, cx| state.focus(window, cx));
        Picking {
            of,
            filter,
            found: Vec::new(),
            loading: false,
            error: None,
            read_id: 0,
            _typed: typed,
        }
    }

    /// Starts reading what `repository` offers, off the UI thread: the read's number, for
    /// [`Picking::take`], and its result.
    pub(crate) fn read(&mut self, repository: Repository, cx: &mut App) -> (u64, Task<Found>) {
        self.loading = true;
        self.error = None;
        self.read_id = crate::pulls::next_read();
        let of = self.of;
        let typed = self.filter.read(cx).value().trim().to_owned();
        let connect = cx.default_global::<GitHub>().clone();
        let read = crate::busy::read("Reading from GitHub...", cx, async move {
            let mut client = connect.0(&repository.host)?;
            Ok(match of {
                Pick::Label => (client.repo_labels(&repository)?.into_iter())
                    .map(Choice::from)
                    .collect(),
                Pick::Assignee | Pick::Reviewer => {
                    let users = client.assignable_users(&repository, &typed)?;
                    users.into_iter().map(Choice::from).collect()
                }
            })
        });
        (self.read_id, read)
    }

    /// Takes what read `read_id` found, unless a later one replaced it.
    pub(crate) fn take(&mut self, read_id: u64, found: Found) {
        if read_id != self.read_id {
            return;
        }
        self.loading = false;
        match found {
            Ok(found) => self.found = found,
            Err(error) => self.error = Some(error),
        }
    }

    /// The filter box, and those found that are not `applied` (by id and name), each a pill
    /// that `pick`s it.
    pub(crate) fn list<V: 'static>(
        &self,
        applied: impl Fn(&str, &str) -> bool,
        cx: &Context<V>,
        pick: impl Fn(&mut V, Choice, &mut Window, &mut Context<V>) + Clone + 'static,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let typed = self.filter.read(cx).value().trim().to_lowercase();
        let choices: Vec<&Choice> = (self.found.iter())
            .filter(|c| !applied(&c.id, &c.name))
            .filter(|c| self.of != Pick::Label || c.name.to_lowercase().contains(&typed))
            .collect();
        let none = choices.is_empty().then(|| {
            let why = match (&self.error, self.loading) {
                (Some(error), _) => error.clone(),
                (None, true) => "Reading...".into(),
                (None, false) => format!("no other {}", self.of.word()),
            };
            div().text_xs().text_color(muted).child(why)
        });
        let choices = choices.into_iter().enumerate().map(|(i, choice)| {
            let (choice, pick) = (choice.clone(), pick.clone());
            let selector = format!("pick-{}", choice.id);
            choice
                .pill(("pick", i), IconName::Plus, "Add it", cx)
                .debug_selector(move || selector)
                .on_click(cx.listener(move |this, _, window, cx| {
                    pick(this, choice.clone(), window, cx);
                }))
        });
        v_flex()
            .gap_1()
            .child(Input::new(&self.filter).small())
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .children(choices)
                    .children(none),
            )
            .into_any_element()
    }
}
