//! The key bindings of the settings tab: the file's own, and with something typed in the box
//! over them the defaults and the actions without keys, each to be changed.

use detente_core::palette;
use detente_core::settings::{Choice, with_leader};
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::input::{InputEvent, InputState};
use gpui::component::{ActiveTheme as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, SharedString, Subscription, Window, div};

use super::rows::{BOX, Row};
use super::{LABEL, SettingsView, wide};
use crate::keys::Bound;

/// How many bindings are listed at most: typing more finds the others.
const LISTED: usize = 40;

/// How wide the names of the actions, and the keys, are.
const ACTION: f32 = 320.;
const KEYS: f32 = 180.;

/// The key bindings listed, and the one being changed.
pub(super) struct Keys {
    all: Vec<Bound>,
    /// What each is found by: its action's title, keys, and context.
    texts: Vec<String>,
    find: Entity<InputState>,
    changing: Option<Changing>,
}

/// Keys being given to an action.
struct Changing {
    /// The binding they are changed or added from.
    from: Bound,
    /// Whether they are in place of its.
    in_place: bool,
    context: Entity<InputState>,
    keys: Entity<InputState>,
    /// While the keys pressed are written in the box of the keys.
    recording: Option<Subscription>,
    /// Why they were not written.
    error: Option<String>,
}

impl Changing {
    /// The binding the keys are in place of.
    fn was(&self) -> Option<&Bound> {
        self.in_place.then_some(&self.from)
    }
}

impl Keys {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Keys {
        let find = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Find an action, keys, or a context")
        });
        cx.subscribe(&find, |_, _, event, cx| {
            if let InputEvent::Change = event {
                cx.notify();
            }
        })
        .detach();
        Keys {
            all: Vec::new(),
            texts: Vec::new(),
            find,
            changing: None,
        }
    }
}

/// The title of the action named `action`, as [`Bound::action`].
fn title(action: &str) -> String {
    match action {
        "" => "Nothing".to_owned(),
        action => palette::title(action),
    }
}

/// A small button of `bound`, named `settings-key-NAME-CONTEXT-KEYS-ACTION`, also for tests.
fn button(name: &str, bound: &Bound, label: &'static str) -> Button {
    let (context, keys, action) = (&bound.context, &bound.keys, &bound.action);
    let id = format!("settings-key-{name}-{context}-{keys}-{action}");
    let selector = id.clone();
    Button::new(SharedString::from(id))
        .small()
        .ghost()
        .label(label)
        .debug_selector(move || selector)
}

/// What the settings file is to say of `bound`'s keys.
fn choice(bound: &Bound, action: Option<&str>) -> Choice {
    Choice::Key {
        context: bound.context.clone(),
        keys: bound.keys.clone(),
        action: action.map(str::to_owned),
    }
}

/// What takes `bound` out: the file's own goes, a default is said to do nothing.
fn without(bound: &Bound) -> Choice {
    choice(bound, (!bound.own).then_some(""))
}

/// What `keys` do in `context` by another binding than `but`.
fn taken<'a>(
    all: &'a [Bound],
    context: &str,
    keys: &str,
    but: Option<&Bound>,
    cx: &App,
) -> Option<&'a Bound> {
    let leader = crate::settings::settings(cx).leader;
    let keys = with_leader(keys, &leader);
    all.iter().find(|bound| {
        !bound.keys.is_empty()
            && !bound.action.is_empty()
            && Some(*bound) != but
            && bound.context == context
            && with_leader(&bound.keys, &leader) == keys
    })
}

impl SettingsView {
    pub(super) fn sync_keys(&mut self, cx: &mut Context<Self>) {
        self.keys.all = crate::keys::bound(cx);
        self.keys.texts = (self.keys.all.iter())
            .map(|b| format!("{} {} {}", title(&b.action), b.keys, b.context))
            .collect();
    }

    /// Opens the boxes giving the action of `bound` keys, `in_place` of its own or beside them.
    fn change_keys(
        &mut self,
        bound: Bound,
        in_place: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = if in_place {
            bound.keys.clone()
        } else {
            String::new()
        };
        let [context, keys] = [bound.context.clone(), keys].map(|text| {
            let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
            cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.save_keys(window, cx),
                // What the keys do now is said beside them.
                InputEvent::Change => cx.notify(),
                _ => {}
            })
            .detach();
            input
        });
        self.keys.changing = Some(Changing {
            from: bound,
            in_place,
            context,
            keys,
            recording: None,
            error: None,
        });
        self.record(window, cx);
    }

    /// Starts writing the keys pressed in the box of the keys, over what it has, or stops.
    fn record(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(changing) = &mut self.keys.changing else {
            return;
        };
        cx.notify();
        if changing.recording.take().is_some() {
            return;
        }
        window.focus(&self.focus, cx);
        let (view, own) = (cx.weak_entity(), window.window_handle());
        let mut first = true;
        let recording = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != own {
                return;
            }
            let pressed = event.keystroke.unparse(cx.platform_info().os);
            let taken = view.update(cx, |this, cx| {
                this.recorded(&pressed, std::mem::take(&mut first), window, cx)
            });
            if taken.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        changing.recording = Some(recording);
    }

    /// Writes `pressed` in the box of the keys, over what it has when it is the `first`. Returns
    /// whether it was: not once the focus went elsewhere, which ends it.
    fn recorded(
        &mut self,
        pressed: &str,
        first: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let here = self.focus.is_focused(window);
        let Some(changing) = &mut self.keys.changing else {
            return false;
        };
        if !here {
            changing.recording = None;
            cx.notify();
            return false;
        }
        changing.keys.update(cx, |keys, cx| {
            let keys_now = match first {
                true => pressed.to_owned(),
                false => format!("{} {pressed}", keys.value()),
            };
            keys.set_value(keys_now, window, cx);
        });
        cx.notify();
        true
    }

    /// Writes the keys in the boxes, and that those they are in place of do nothing now.
    fn save_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(changing) = &mut self.keys.changing else {
            return;
        };
        changing.recording = None;
        let read = |input: &Entity<InputState>| {
            let text = input.read(cx).value();
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let to = Bound {
            context: read(&changing.context),
            keys: read(&changing.keys),
            action: changing.from.action.clone(),
            own: true,
        };
        let was = changing.was().cloned();
        let same = |was: &Bound| was.context == to.context && was.keys == to.keys;
        let done = if to.keys.is_empty() || to.context.is_empty() {
            Err("it needs keys and a context".to_owned())
        } else if was.as_ref().is_some_and(same) {
            Ok(())
        } else {
            let keys = with_leader(&to.keys, &crate::settings::settings(cx).leader);
            crate::settings::is_context(&to.context, cx)
                .and_then(|()| crate::settings::binding(&to.context, &keys, &to.action, cx))
                .and_then(|_| Self::make(choice(&to, Some(&to.action)), window, cx))
                .and_then(|()| match &was {
                    Some(was) => Self::make(without(was), window, cx),
                    None => Ok(()),
                })
        };
        match done {
            Ok(()) => {
                self.keys.changing = None;
                window.focus(&self.focus, cx);
            }
            Err(error) => {
                if let Some(changing) = &mut self.keys.changing {
                    changing.error = Some(error);
                }
            }
        }
        cx.notify();
    }

    /// The boxes of the keys `changing` gives.
    fn changing(&self, changing: &Changing, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let recording = changing.recording.is_some();
        let label = if recording { "Stop" } else { "Record" };
        let named = |name: &'static str, label: &'static str| {
            let id = format!("settings-keys-{name}");
            let selector = id.clone();
            Button::new(SharedString::from(id))
                .small()
                .label(label)
                .debug_selector(move || selector)
        };
        let record = named("record", label)
            .outline()
            .selected(recording)
            .on_click(cx.listener(|this, _, window, cx| this.record(window, cx)));
        let save = named("save", "Save")
            .primary()
            .on_click(cx.listener(|this, _, window, cx| this.save_keys(window, cx)));
        let cancel =
            named("cancel", "Cancel")
                .ghost()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.keys.changing = None;
                    window.focus(&this.focus, cx);
                    cx.notify();
                }));
        let row = h_flex()
            .gap_2()
            .child(
                div()
                    .w(wide(LABEL - 8.))
                    .truncate()
                    .child(title(&changing.from.action)),
            )
            .child(Self::boxed(
                &changing.keys,
                "settings-keys-keys".into(),
                200.,
            ))
            .child(record)
            .child("in")
            .child(Self::boxed(
                &changing.context,
                "settings-keys-context".into(),
                200.,
            ))
            .child(save)
            .child(cancel);
        let (context, keys) = (changing.context.read(cx), changing.keys.read(cx));
        let (context, keys) = (context.value(), keys.value());
        let taken = taken(&self.keys.all, &context, &keys, changing.was(), cx);
        let said = match (taken, recording) {
            (Some(other), _) => format!("In place of {}.", title(&other.action)),
            (None, true) => "Press the keys, then Stop or Save.".to_owned(),
            (None, false) => "Keys one after another are separated by spaces, and may use \
                              <leader>. The context is global, or where they work, e.g. \
                              Workspace, Code, or Diff."
                .to_owned(),
        };
        let said = div()
            .pl(wide(LABEL))
            .text_sm()
            .text_color(muted)
            .debug_selector(|| "settings-keys-said".into())
            .child(said);
        Self::with_error(
            v_flex().gap_1().child(row).child(said),
            changing.error.as_ref(),
            cx,
        )
    }

    /// The row of `bound`.
    fn bound(&self, bound: &Bound, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let mono = cx.theme().mono_font_family.clone();
        let opens = |name: &str, label: &'static str, in_place: bool, cx: &mut Context<Self>| {
            let bound = bound.clone();
            button(name, &bound, label).on_click(cx.listener(move |this, _, window, cx| {
                this.change_keys(bound.clone(), in_place, window, cx);
            }))
        };
        let (acts, has) = (!bound.action.is_empty(), !bound.keys.is_empty());
        let change = (acts && has).then(|| opens("change", "Change", true, cx));
        let add = acts.then(|| opens("add", "Add Keys", false, cx));
        let remove = has.then(|| {
            let label = if bound.own { "Remove" } else { "Unbind" };
            let choice = without(bound);
            button("remove", bound, label).on_click(cx.listener(move |_, _, window, cx| {
                let choice = choice.clone();
                let set = crate::appearance::SetSetting { choice };
                window.dispatch_action(Box::new(set), cx);
            }))
        });
        h_flex()
            .gap_2()
            .child(div().w(wide(ACTION)).truncate().child(title(&bound.action)))
            .child((div().w(wide(KEYS)).truncate().font_family(mono)).child(bound.keys.clone()))
            .child((div().w(wide(KEYS)).truncate().text_color(muted)).child(bound.context.clone()))
            .children(change)
            .children(add)
            .children(remove)
            .into_any_element()
    }

    /// The bindings found by what is typed over them, the file's own without anything.
    pub(super) fn key_bindings(&self, cx: &mut Context<Self>) -> Vec<Row> {
        let query = self.keys.find.read(cx).value().trim().to_lowercase();
        let found: Vec<usize> = match query.is_empty() {
            true => (0..self.keys.all.len())
                .filter(|at| self.keys.all[*at].own)
                .collect(),
            // Not those that only have its letters in order, as most have.
            false => (palette::rank(&query, &self.keys.texts).into_iter())
                .filter(|at| {
                    let text = self.keys.texts[*at].to_lowercase();
                    query.split_whitespace().all(|word| text.contains(word))
                })
                .collect(),
        };
        let find = Self::boxed(&self.keys.find, "settings-keys-find".into(), BOX);
        let mut rows = vec![Row::new("keys shortcuts", false, h_flex().child(find))];
        let mut changing = self.keys.changing.as_ref();
        for at in found.iter().take(LISTED) {
            let bound = &self.keys.all[*at];
            // Under the one it is of.
            let changing = changing.take_if(|changing| changing.from == *bound);
            let row = v_flex()
                .gap_2()
                .child(self.bound(bound, cx))
                .children(changing.map(|changing| self.changing(changing, cx)));
            rows.push(Row::new(&self.keys.texts[*at], bound.own, row));
        }
        if let Some(changing) = changing {
            rows.insert(1, Row::new("", false, self.changing(changing, cx)));
        }
        let more = found.len().saturating_sub(LISTED);
        match (query.is_empty(), found.is_empty()) {
            (true, true) => rows.push(Row::note(
                "The settings file changes none. Type to find the default ones, and the \
                 actions without keys.",
                cx,
            )),
            (true, false) => rows.push(Row::note(
                "These are the settings file's. Type to find the others.",
                cx,
            )),
            (false, true) => rows.push(Row::note("None match.", cx)),
            _ if more > 0 => rows.push(Row::note(format!("{more} more match."), cx)),
            _ => {}
        }
        rows
    }
}
