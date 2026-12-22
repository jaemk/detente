//! The command palette (WORKSP-12): every action the focused view can take, by title, with the
//! key bound to it there. Typing filters them (`detente_core::palette::rank`), and enter or a
//! click runs one on what had the keys before.

use detente_core::palette;
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui::{
    Action, AnyElement, Context, Entity, FocusHandle, KeyBinding, ScrollHandle, Window, div,
    prelude::*, px,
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
    scroll: ScrollHandle,
    _typed: gpui::Subscription,
}

/// Makes an entry of the text typed, when it is one that can be chosen.
pub type Typed = Box<dyn Fn(&str) -> Option<Entry>>;

pub struct Entry {
    pub action: Box<dyn Action>,
    pub title: String,
    /// The first sentence of the action's documentation.
    pub doc: Option<String>,
    /// The keys bound to it where the keys were.
    pub keys: Option<String>,
    /// Run lately, so listed first.
    pub recent: bool,
    /// The font its title is drawn in while it is highlighted: a font's own.
    pub font: Option<gpui::SharedString>,
}

impl Entry {
    /// One that runs `action`, titled `title` with `doc` under it.
    pub fn new(action: impl Action, title: impl Into<String>, doc: Option<String>) -> Self {
        Entry {
            action: Box::new(action),
            title: title.into(),
            doc,
            keys: None,
            recent: false,
            font: None,
        }
    }
}

impl Palette {
    /// The text typed.
    pub fn text(&self, cx: &gpui::App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// Highlights the entry shown at `index`, scrolled to.
    pub(crate) fn highlight(&mut self, index: usize) {
        self.chosen = index;
        self.scroll.scroll_to_item(index);
    }
}

/// The actions the palette ran, by name, most recent first.
#[derive(Default)]
pub struct RecentCommands(pub Vec<String>);

impl gpui::Global for RecentCommands {}

/// How many recently run commands the palette lists first.
const RECENT: usize = 5;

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

impl Workspace {
    /// Opens the palette on the actions the focused element can take, or closes it when open.
    pub fn palette_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            self.palette_close(window, cx);
            return;
        }
        let restore = window.focused(cx);
        let vim = crate::settings::settings(cx).vim;
        let docs = cx.action_documentation().clone();
        let mut entries: Vec<Entry> = window
            .available_actions(cx)
            .into_iter()
            .filter(|action| {
                let name = action.name();
                (name.starts_with("detente::") || (vim && name.starts_with("vim::")))
                    && !HIDDEN.contains(&name)
            })
            .map(|action| {
                let name = action.name();
                // The last binding wins, as the keymap's precedence goes.
                let keys = match &restore {
                    Some(focus) => window.bindings_for_action_in(action.as_ref(), focus).pop(),
                    None => gpui::KeyContext::parse(crate::WORKSPACE_CONTEXT)
                        .ok()
                        .and_then(|context| {
                            window.highest_precedence_binding_for_action_in_context(
                                action.as_ref(),
                                context,
                            )
                        }),
                }
                .map(|binding| binding_text(&binding, cx));
                Entry {
                    title: palette::title(name),
                    doc: docs
                        .get(name)
                        .map(|doc| palette::without_refs(&first_sentence(doc))),
                    keys,
                    recent: false,
                    font: None,
                    action,
                }
            })
            .collect();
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
            scroll: ScrollHandle::new(),
            _typed: typed,
        });
        cx.notify();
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
        palette.shown = palette::rank(&query, &titles);
        let text = query.trim();
        let made = (palette
            .typed
            .as_ref()
            .filter(|_| palette.typed_empty || !text.is_empty()))
        .and_then(|make| make(text));
        if let Some(entry) = made {
            palette.shown.push(palette.entries.len());
            palette.entries.push(entry);
            palette.made = true;
        }
        palette.chosen = 0;
        palette.scroll.scroll_to_item(0);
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
            let input = palette.input.clone();
            input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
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
    fn palette_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(palette) = self.palette.as_mut() else {
            return;
        };
        let len = palette.shown.len() as isize;
        if len > 0 {
            palette.chosen = (palette.chosen as isize + by).rem_euclid(len) as usize;
            palette.scroll.scroll_to_item(palette.chosen);
        }
        self.palette_preview(cx);
        cx.notify();
    }

    /// Closes the palette and runs the entry shown at `index`, or the highlighted one, on what
    /// had the keys before.
    pub fn palette_run(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(palette) = self.palette.take() else {
            return;
        };
        // The entry run writes its choice, which then shows.
        crate::settings::preview(None, cx);
        let at = palette.shown.get(index.unwrap_or(palette.chosen)).copied();
        let entry = at.map(|at| &palette.entries[at]);
        // A link typed is no command to list again.
        let made = palette.made && at.is_some_and(|at| at + 1 == palette.entries.len());
        if let Some(focus) = &palette.restore {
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

    /// The palette over the window's top, when open.
    pub fn render_palette(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let palette = self.palette.as_ref()?;
        let theme = cx.theme();
        let (muted, active, hover) = (theme.muted_foreground, theme.list_active, theme.list_hover);
        let width = px(560.);
        let left = ((window.viewport_size().width - width) / 2.).max(px(0.));
        let rows =
            palette.shown.iter().enumerate().map(|(i, &at)| {
                let entry = &palette.entries[at];
                h_flex()
                    .id(("palette-row", i))
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .when(i == palette.chosen, |d| d.bg(active))
                    .hover(|d| d.bg(hover))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    // Only the highlighted one's: each font shown is loaded.
                                    .when_some(
                                        entry.font.clone().filter(|_| i == palette.chosen),
                                        |d, font| d.font_family(font),
                                    )
                                    .child(entry.title.clone()),
                            )
                            .children(entry.doc.clone().map(|doc| {
                                div().text_xs().text_color(muted).truncate().child(doc)
                            })),
                    )
                    .when(entry.recent, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(muted)
                                .child("recent"),
                        )
                    })
                    .children(
                        entry
                            .keys
                            .clone()
                            .map(|keys| div().flex_none().text_xs().text_color(muted).child(keys)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.palette_run(Some(i), window, cx);
                    }))
            });
        let empty = palette
            .shown
            .is_empty()
            .then(|| div().px_2().py_1().text_color(muted).child(palette.empty));
        let panel = v_flex()
            .id("palette")
            .debug_selector(|| "palette".into())
            // Clicks and scrolling stay in it, not reaching the view under it.
            .occlude()
            .key_context(PICKER_CONTEXT)
            .w(width)
            .max_h(px(420.))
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
            .child(
                v_flex()
                    .id("palette-list")
                    .flex_1()
                    .min_h_0()
                    .p_1()
                    .overflow_y_scroll()
                    .track_scroll(&palette.scroll)
                    .children(rows)
                    .children(empty),
            );
        Some(
            gpui::deferred(
                gpui::anchored()
                    .position(gpui::point(left, px(48.)))
                    .snap_to_window()
                    .child(panel),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
