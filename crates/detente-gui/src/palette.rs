//! The command palette (WORKSP-12): every action the focused element or the shown view can take,
//! by title, with the key bound to it there. Typing filters them (`detente_core::palette`), and
//! enter or a click runs one where it is taken.

use detente_core::palette;
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::component::spinner::Spinner;
use gpui::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui::{
    Action, AnyElement, App, Context, Entity, FocusHandle, Focusable, KeyBinding,
    ListSizingBehavior, ScrollStrategy, SharedString, Task, UniformListScrollHandle, Window, div,
    prelude::*, px, uniform_list,
};

use crate::appearance::SetSetting;
use crate::workspace::Workspace;
use crate::{Cancel, Confirm, PICKER_CONTEXT, SelectNext, SelectPrevious};

/// Actions the palette does not list: its own, and the keys of pickers.
const HIDDEN: [&str; 5] = [
    "detente::CommandPalette",
    "detente::Confirm",
    "detente::Cancel",
    "detente::SelectNext",
    "detente::SelectPrevious",
];

/// The open palette.
pub struct Palette {
    input: Entity<InputState>,
    /// Every action listed, by title.
    pub entries: Vec<Entry>,
    /// The entries matching what is typed, best first, as indices into `entries`.
    pub shown: Vec<usize>,
    /// The highlighted one, an index into `shown`.
    pub chosen: usize,
    /// What had the keys before: they go back to it, and the action runs on it.
    restore: Option<FocusHandle>,
    /// Whether it lists commands, which it then remembers as run lately; else it picks
    /// something else, e.g. a revision to compare with.
    commands: bool,
    /// Whether highlighting an entry shows what choosing it would, as for themes.
    preview: bool,
    /// What it says when nothing matches.
    empty: &'static str,
    /// Makes an entry of what is typed, listed after those that match.
    typed: Option<Typed>,
    /// Whether `typed` makes something of no text too.
    typed_empty: bool,
    /// Whether the last of `entries` is one it made.
    made: bool,
    /// Reads what it lists: until it ends there is nothing to choose.
    reading: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    _typed: gpui::Subscription,
}

/// Makes an entry of the text typed, when it is one that can be chosen.
pub type Typed = Box<dyn Fn(&str) -> Option<Entry>>;

/// What a palette lists once it is read, or why it has nothing to list.
pub type Listed = Result<(Vec<Entry>, Option<Typed>), String>;

pub struct Entry {
    pub action: Box<dyn Action>,
    pub title: String,
    /// The first sentence of the action's documentation.
    pub doc: Option<String>,
    /// The keys bound to it where it runs, or that it is the one in use.
    pub keys: Option<String>,
    /// The menu a command is in.
    pub menu: Option<SharedString>,
    /// Run lately, so listed first.
    pub recent: bool,
    /// The font its title is drawn in while it is highlighted: a font's own.
    pub font: Option<SharedString>,
    /// Other names it is found by.
    also: Vec<String>,
    /// Where it runs, when not where the keys were.
    place: Option<FocusHandle>,
    /// Whether it cannot be chosen, and its title says why.
    refused: bool,
}

impl Entry {
    /// One that runs `action`, titled `title` with `doc` under it.
    pub fn new(action: impl Action, title: impl Into<String>, doc: Option<String>) -> Self {
        Entry::of(Box::new(action), title.into(), doc)
    }

    pub fn of(action: Box<dyn Action>, title: String, doc: Option<String>) -> Self {
        Entry {
            action,
            title,
            doc,
            keys: None,
            menu: None,
            recent: false,
            font: None,
            also: Vec::new(),
            place: None,
            refused: false,
        }
    }

    /// One that says `why` nothing is made of what is typed.
    pub fn refused(why: String) -> Self {
        let mut entry = Entry::new(gpui::NoAction, why, None);
        entry.refused = true;
        entry
    }

    /// Finds it by its doc too: who made a commit, and when.
    pub fn found_by_doc(mut self) -> Self {
        let doc = self.doc.as_deref().unwrap_or_default();
        self.also.push(format!("{} {doc}", self.title));
        self
    }

    /// Whether one of its names has each word of `text`.
    fn is_named(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        let has = |name: &String| {
            let name = name.to_lowercase();
            text.split_whitespace().all(|word| name.contains(word))
        };
        has(&self.title) || self.also.iter().any(has)
    }

    /// Says that it is the one in use, when `is`.
    pub fn in_use(mut self, is: bool) -> Self {
        self.keys = is.then(|| IN_USE.to_owned());
        self
    }
}

/// What the entry in use says where a command has its keys.
pub const IN_USE: &str = "in use";

impl Palette {
    /// The text typed.
    pub fn text(&self, cx: &gpui::App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// Whether what it lists is still read.
    pub fn is_reading(&self) -> bool {
        self.reading.is_some()
    }

    /// Whether the entry shown at `index`, or the highlighted one, can be chosen.
    fn has_choice(&self, index: Option<usize>) -> bool {
        let at = self.shown.get(index.unwrap_or(self.chosen));
        !self.is_reading() && at.is_some_and(|&at| !self.entries[at].refused)
    }

    /// Highlights the entry shown at `index`, scrolled to.
    pub(crate) fn highlight(&mut self, index: usize) {
        self.chosen = index;
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
    }
}

/// The actions the palette ran, by name, most recent first.
#[derive(Default)]
pub struct RecentCommands(pub Vec<String>);

impl gpui::Global for RecentCommands {}

/// How many recently run commands the palette lists first.
const RECENT: usize = 5;

/// How far under the window's top the palette is, in pixels.
const TOP: f32 = 48.;

/// How wide the palette is, in rems.
const WIDTH: f32 = 43.;

/// A binding's keys as the platform writes them: `ctrl-k ctrl-o`, or symbols on macOS.
pub fn binding_text(binding: &KeyBinding, cx: &gpui::App) -> String {
    let os = cx.platform_info().os;
    binding
        .keystrokes()
        .iter()
        .map(|k| match os {
            gpui::OperatingSystem::Mac => k.display(os).to_string(),
            _ => k.unparse(os),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The first sentence of `doc`, on one line.
fn first_sentence(doc: &str) -> String {
    let doc = doc.split_whitespace().collect::<Vec<_>>().join(" ");
    match doc.find(". ") {
        Some(end) => doc[..=end].to_owned(),
        None => doc,
    }
}

impl Palette {
    /// What gets the keys once it is closed.
    pub(crate) fn under(&self) -> Option<FocusHandle> {
        self.restore.clone()
    }

    /// Has it give the keys to `focus` once it is closed, and has them until then.
    pub(crate) fn gives_back(&mut self, focus: FocusHandle, window: &mut Window, cx: &mut App) {
        self.restore = Some(focus);
        window.focus(&self.input.focus_handle(cx), cx);
    }
}

impl Workspace {
    /// Opens the palette on the actions that what has the keys can take, and those only the
    /// shown view can, or closes it when open. Those in a menu are listed as they are there.
    pub fn palette_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            self.palette_close(window, cx);
            return;
        }
        let shown = self.active_view().map(|view| view.focus_handle(cx));
        let places = window.focused(cx).into_iter().chain(shown);
        let places: Vec<FocusHandle> = places.chain(self.focus.clone()).collect();
        let vim = crate::settings::settings(cx).vim;
        let docs = cx.action_documentation().clone();
        let menus = crate::menu_bar::labels(cx);
        let names: Vec<&'static str> = (cx.all_action_names().iter().copied())
            .filter(|name| {
                let own = name.starts_with("detente::") || (vim && name.starts_with("vim::"));
                (own || menus.contains_key(name)) && !HIDDEN.contains(name)
            })
            .collect();
        let mut entries = Vec::new();
        for name in names {
            // One that acts on something it is given is no command.
            let Ok(action) = cx.build_action(name, None) else {
                continue;
            };
            let takes =
                |place: &&FocusHandle| window.is_action_available_in(action.as_ref(), place, cx);
            let Some(place) = places.iter().find(takes) else {
                continue;
            };
            // The last binding wins, as the keymap's precedence goes.
            let binding = window.bindings_for_action_in(action.as_ref(), place).pop();
            let named = palette::title(name);
            let doc = (docs.get(name)).map(|doc| palette::without_refs(&first_sentence(doc)));
            let (title, menu) = match menus.get(name) {
                Some((label, menu)) => (label.clone(), Some(menu.clone())),
                None => (named.clone(), None),
            };
            let mut entry = Entry::of(action, title, doc);
            entry.also = match &menu {
                Some(menu) => vec![format!("{menu}: {} {named}", entry.title), named],
                None => Vec::new(),
            };
            entry.menu = menu;
            entry.keys = binding.map(|binding| binding_text(&binding, cx));
            entry.place = (places.first() != Some(place)).then(|| place.clone());
            entries.push(entry);
        }
        entries.sort_by(|a, b| a.title.cmp(&b.title));
        let recent = cx.try_global::<RecentCommands>().map(|r| r.0.clone());
        let first = palette::recent_first(
            &mut entries,
            |e| e.action.name(),
            recent.as_deref().unwrap_or_default(),
        );
        for entry in &mut entries[..first] {
            entry.recent = true;
        }
        self.palette_show(entries, "Type a command", "no commands match", window, cx);
        if let Some(palette) = self.palette.as_mut() {
            palette.commands = true;
            palette.typed = Some(Box::new(crate::links::entry));
        }
    }

    /// Opens the palette on `entries` instead of the commands: choosing one runs its action on
    /// what had the keys before.
    pub fn palette_show(
        &mut self,
        entries: Vec<Entry>,
        placeholder: &'static str,
        empty: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let restore = match self.palette.take() {
            Some(palette) => palette.restore,
            None => window.focused(cx),
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let typed =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => this.palette_filter(cx),
                    InputEvent::PressEnter { .. } => this.palette_run(None, window, cx),
                    _ => {}
                },
            );
        input.update(cx, |input, cx| input.focus(window, cx));
        crate::settings::preview(None, cx);
        self.palette = Some(Palette {
            input,
            preview: false,
            shown: (0..entries.len()).collect(),
            entries,
            chosen: 0,
            restore,
            commands: false,
            empty,
            typed: None,
            typed_empty: false,
            made: false,
            reading: None,
            scroll: UniformListScrollHandle::new(),
            _typed: typed,
        });
        cx.notify();
    }

    /// Opens the palette to pick something `read` finds off the UI thread, which `list` then makes
    /// entries of. What is typed meanwhile narrows them, and closing it drops them.
    pub(crate) fn palette_read<T: Send + 'static>(
        &mut self,
        placeholder: &'static str,
        empty: &'static str,
        read: impl FnOnce() -> Result<T, String> + Send + 'static,
        list: impl FnOnce(T) -> Listed + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette_show(Vec::new(), placeholder, empty, window, cx);
        let read = cx.background_spawn(async move { read() });
        let reading = cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            let _ = this.update_in(cx, |this, window, cx| match read.map(list) {
                Ok(Ok((entries, typed))) => {
                    if let Some(palette) = this.palette.as_mut() {
                        palette.reading = None;
                        palette.entries = entries;
                        palette.typed = typed;
                    }
                    this.palette_filter(cx);
                }
                Ok(Err(nothing)) => {
                    this.palette_close(window, cx);
                    this.tell(nothing, cx);
                }
                Err(error) => {
                    this.palette_close(window, cx);
                    this.tell_failed(error, cx);
                }
            });
        });
        if let Some(palette) = self.palette.as_mut() {
            palette.reading = Some(reading);
        }
    }

    /// Lists the entries matching what is typed, highlighting the best.
    fn palette_filter(&mut self, cx: &mut Context<Self>) {
        let Some(palette) = self.palette.as_mut() else {
            return;
        };
        let query = palette.input.read(cx).value().to_string();
        if std::mem::take(&mut palette.made) {
            palette.entries.pop();
        }
        let titles: Vec<String> = palette.entries.iter().map(|e| e.title.clone()).collect();
        let also: Vec<Vec<String>> = palette.entries.iter().map(|e| e.also.clone()).collect();
        palette.shown = palette::rank_also(&query, &titles, &also);
        if palette.commands {
            let docs: Vec<Option<&str>> =
                (palette.entries.iter()).map(|e| e.doc.as_deref()).collect();
            let mut by_doc = palette::rank_docs(&query, &docs);
            by_doc.retain(|i| !palette.shown.contains(i));
            palette.shown.extend(by_doc);
        }
        let text = query.trim();
        let made = (palette
            .typed
            .as_ref()
            .filter(|_| palette.typed_empty || !text.is_empty()))
        .and_then(|make| make(text))
        .or_else(|| {
            let unknown = palette.commands && !palette.entries.iter().any(|e| e.is_named(text));
            unknown.then(|| crate::settings_view::find_entry(text))?
        });
        if let Some(entry) = made {
            palette.shown.push(palette.entries.len());
            palette.entries.push(entry);
            palette.made = true;
        }
        palette.chosen = 0;
        palette.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.palette_preview(cx);
        cx.notify();
    }

    /// Lists what `typed` makes of the text typed after the entries matching it, with `text`
    /// typed already.
    pub(crate) fn palette_types(
        &mut self,
        text: &str,
        typed: Typed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(palette) = self.palette.as_mut() {
            palette.typed = Some(typed);
            self.palette_text(text.to_owned(), window, cx);
        }
    }

    /// Selects what is typed in the palette.
    pub(crate) fn palette_select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(palette) = self.palette.as_ref() {
            let input = palette.input.clone();
            input.update(cx, |input, cx| input.select_all(window, cx));
        }
    }

    /// Has `text` typed in the palette.
    pub(crate) fn palette_text(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(palette) = self.palette.as_ref() {
            let input = palette.input.clone();
            input.update(cx, |input, cx| input.set_value(text, window, cx));
            self.palette_filter(cx);
        }
    }

    /// Has what [`Workspace::palette_types`] was given make something of no text too.
    pub(crate) fn palette_types_empty(&mut self) {
        if let Some(palette) = self.palette.as_mut() {
            palette.typed_empty = true;
        }
    }

    /// Shows what the highlighted entry would give, in a list that previews.
    fn palette_preview(&mut self, cx: &mut Context<Self>) {
        let Some(palette) = self.palette.as_ref().filter(|p| p.preview) else {
            return;
        };
        let highlighted = palette.shown.get(palette.chosen);
        let choice = highlighted
            .and_then(|&at| palette.entries[at].action.as_any().downcast_ref())
            .map(|set: &SetSetting| set.choice.clone());
        crate::settings::preview(choice, cx);
    }

    /// Makes the open list show each entry as it is highlighted, starting with this one.
    pub(crate) fn palette_previews(&mut self, cx: &mut Context<Self>) {
        if let Some(palette) = self.palette.as_mut() {
            palette.preview = true;
        }
        self.palette_preview(cx);
    }

    /// Highlights the entry `by` after the highlighted one, wrapping.
    pub(crate) fn palette_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(palette) = self.palette.as_mut() else {
            return;
        };
        let len = palette.shown.len() as isize;
        if len > 0 {
            palette.chosen = (palette.chosen as isize + by).rem_euclid(len) as usize;
            let scroll = &palette.scroll;
            scroll.scroll_to_item(palette.chosen, ScrollStrategy::Nearest);
        }
        self.palette_preview(cx);
        cx.notify();
    }

    /// Closes the palette and runs the entry shown at `index`, or the highlighted one, on what
    /// had the keys before. With nothing to run it stays open, for what is typed next.
    pub fn palette_run(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(palette) = (self.palette).take_if(|palette| palette.has_choice(index)) else {
            return;
        };
        // The entry run writes its choice, which then shows.
        crate::settings::preview(None, cx);
        let at = palette.shown.get(index.unwrap_or(palette.chosen)).copied();
        let entry = at.map(|at| &palette.entries[at]);
        // A link typed is no command to list again.
        let made = palette.made && at.is_some_and(|at| at + 1 == palette.entries.len());
        let place = entry.and_then(|entry| entry.place.as_ref());
        if let Some(focus) = place.or(palette.restore.as_ref()) {
            window.focus(focus, cx);
        }
        if let Some(entry) = entry {
            if palette.commands && !made {
                let name = entry.action.name().to_owned();
                let recent = &mut cx.default_global::<RecentCommands>().0;
                recent.retain(|r| *r != name);
                recent.insert(0, name);
                recent.truncate(RECENT);
            }
            window.dispatch_action(entry.action.boxed_clone(), cx);
        }
        cx.notify();
    }

    /// Closes the palette, giving the keys back.
    pub fn palette_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::settings::preview(None, cx);
        if let Some(palette) = self.palette.take()
            && let Some(focus) = &palette.restore
        {
            window.focus(focus, cx);
        }
        cx.notify();
    }

    /// The row of the entry shown at `i`, on two lines when `docs`: each row of a list is as high.
    fn palette_row(&self, i: usize, docs: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let palette = self.palette.as_ref()?;
        let entry = &palette.entries[*palette.shown.get(i)?];
        let theme = cx.theme();
        let (muted, active, hover) = (theme.muted_foreground, theme.list_active, theme.list_hover);
        let end = |text: SharedString| div().flex_none().text_xs().text_color(muted).child(text);
        let chosen = i == palette.chosen;
        let doc = docs.then(|| entry.doc.clone().unwrap_or_else(|| " ".into()));
        let menu = match entry.recent {
            true => Some("recent".into()),
            false => entry.menu.clone(),
        };
        let row = h_flex()
            .id(("palette-row", i))
            .w_full()
            .gap_3()
            .px_2()
            .py_1()
            .rounded_sm()
            .when(!entry.refused, |d| {
                (d.cursor_pointer().when(chosen, |d| d.bg(active))).hover(|d| d.bg(hover))
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            // Only the highlighted one's: each font shown is loaded.
                            .when_some(entry.font.clone().filter(|_| chosen), |d, font| {
                                d.font_family(font)
                            })
                            .truncate()
                            .when(entry.refused, |d| d.text_color(theme.danger))
                            // What is listed may have code in its title, as pull requests do.
                            .child(match entry.title.contains('`') {
                                true => crate::chrome::title(&entry.title, cx),
                                false => gpui::StyledText::new(entry.title.clone()),
                            }),
                    )
                    .children(
                        doc.map(|doc| div().text_xs().text_color(muted).truncate().child(doc)),
                    ),
            )
            .children(menu.map(end))
            .children(entry.keys.clone().map(|keys| end(keys.into())))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.palette_run(Some(i), window, cx);
            }));
        Some(row.into_any_element())
    }

    /// The palette over the window's top, when open.
    pub fn render_palette(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let palette = self.palette.as_ref()?;
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let size = window.viewport_size();
        let width = (window.rem_size() * WIDTH).min(size.width);
        let left = ((size.width - width) / 2.).max(px(0.));
        let height = (size.height - px(TOP + 24.)).min(px(520.));
        let highlighted = palette.shown.get(palette.chosen);
        let does = highlighted.filter(|_| palette.commands).map(|&at| {
            div()
                .debug_selector(|| "palette-doc".into())
                .flex_none()
                // Two lines, so the list keeps its height from one entry to the next.
                .h(gpui::rems(3.4))
                .px_3()
                .py_1p5()
                .border_t_1()
                .border_color(theme.border)
                .text_xs()
                .text_color(muted)
                .line_clamp(2)
                .children(palette.entries[at].doc.clone())
        });
        // With nothing typed yet, a list of what is typed has nothing to say.
        let waits = palette.entries.is_empty() && palette.input.read(cx).value().trim().is_empty();
        let empty = match palette.is_reading() {
            true => Some(
                h_flex()
                    .debug_selector(|| "palette-reading".into())
                    .gap_2()
                    .child(Spinner::new().xsmall().color(muted))
                    .child("reading..."),
            ),
            false => (palette.shown.is_empty() && !waits).then(|| div().child(palette.empty)),
        };
        let empty = empty.map(|says| says.px_2().py_1().text_color(muted));
        // Commands take a line each, and say below the list what the highlighted one does.
        let mut listed = palette.shown.iter().map(|&at| &palette.entries[at]);
        let docs = !palette.commands && listed.any(|entry| entry.doc.is_some());
        // Only the rows in view are laid out: a repository may have thousands of branches.
        let list = (!palette.shown.is_empty()).then(|| {
            let rows = cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| this.palette_row(i, docs, cx))
                    .collect::<Vec<_>>()
            });
            uniform_list("palette-list", palette.shown.len(), rows)
                .with_sizing_behavior(ListSizingBehavior::Infer)
                .track_scroll(&palette.scroll)
                .flex_1()
                .min_h_0()
                .p_1()
        });
        let panel = v_flex()
            .id("palette")
            .debug_selector(|| "palette".into())
            // Clicks and scrolling stay in it, not reaching the view under it.
            .occlude()
            .key_context(PICKER_CONTEXT)
            .w(width)
            .max_h(height)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .rounded_md()
            .shadow_lg()
            .overflow_hidden()
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.palette_move(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.palette_move(1, cx)))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| {
                this.palette_run(None, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                this.palette_close(window, cx);
            }))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.palette_close(window, cx);
            }))
            .child(
                div()
                    .p_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(Input::new(&palette.input).small()),
            )
            .children(empty.map(|empty| div().p_1().child(empty)))
            .children(list)
            .children(does);
        Some(
            gpui::deferred(
                gpui::anchored()
                    .position(gpui::point(left, px(TOP)))
                    .snap_to_window()
                    .child(panel),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
