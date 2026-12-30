//! The form in the Runs tab that starts a workflow by hand (REVIEW-14): which, from which branch or
//! tag, and its inputs.

use std::collections::BTreeMap;

use detente_core::git::Repo;
use detente_core::github::{InputKind, Repository, StartInput, Startable, Startables};
use detente_core::outbox;
use gpui::component::button::{Button, ButtonVariants as _};
use gpui::component::checkbox::Checkbox;
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt, h_flex, v_flex,
};
use gpui::{AnyElement, Context, Entity, EventEmitter, SharedString, Window, div, prelude::*};

use crate::diff::GitHub;

/// What the form tells the list it is in.
pub enum StartEvent {
    /// The workflow of this name was started, as this run where GitHub says which.
    Started {
        workflow: String,
        run: Option<u64>,
    },
    /// It was not, or it is not known to be, and why.
    Failed(String),
    Closed,
}

pub struct StartForm {
    repo: Repo,
    /// Once read.
    repository: Option<Repository>,
    /// The branch or tag it is started from.
    pub at: Entity<InputState>,
    /// What can be started there, once read.
    pub found: Option<Startables>,
    /// The file of the workflow chosen.
    pub chosen: Option<String>,
    /// The name of the workflow to choose first.
    wanted: Option<String>,
    /// What was chosen for inputs that are not typed, by name. It stays for those of another
    /// workflow or branch that have the same name.
    picked: BTreeMap<String, String>,
    /// The boxes of inputs that are typed, by name.
    pub typed: BTreeMap<String, Entity<InputState>>,
    /// What those boxes had in them at first, by name.
    given: BTreeMap<String, String>,
    pub reading: bool,
    pub sending: bool,
    pub error: Option<String>,
    /// Counts reads: one that another replaced is dropped.
    turn: u64,
}

impl EventEmitter<StartEvent> for StartForm {}

impl StartForm {
    /// The form for the repository of `repo`, with the workflow named `wanted` chosen when it can
    /// be started, reading them.
    pub fn new(
        repo: Repo,
        wanted: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let at = cx.new(|cx| InputState::new(window, cx).placeholder("The default branch"));
        cx.subscribe_in(&at, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) && this.moved(cx) {
                this.read(window, cx);
            }
        })
        .detach();
        // The button reads another branch's workflows once one is written.
        cx.observe(&at, |_, _, cx| cx.notify()).detach();
        let mut form = StartForm {
            repo,
            repository: None,
            at,
            found: None,
            chosen: None,
            wanted,
            picked: BTreeMap::new(),
            typed: BTreeMap::new(),
            given: BTreeMap::new(),
            reading: false,
            sending: false,
            error: None,
            turn: 0,
        };
        form.read(window, cx);
        form
    }

    fn branch(&self, cx: &Context<Self>) -> String {
        self.at.read(cx).value().trim().to_owned()
    }

    /// Whether another branch is written than the one whose workflows show: none is the default
    /// branch, which is filled in once it is read.
    fn moved(&self, cx: &Context<Self>) -> bool {
        let at = self.branch(cx);
        match &self.found {
            Some(found) => found.at != at,
            None => !at.is_empty(),
        }
    }

    /// Reads what can be started from the branch written, off the UI thread.
    pub fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        self.turn += 1;
        (self.reading, self.error) = (true, None);
        cx.notify();
        let (turn, repo) = (self.turn, self.repo.clone());
        let at = Some(self.branch(cx)).filter(|at| !at.is_empty());
        let connect = cx.default_global::<GitHub>().clone();
        let read = crate::busy::read("Reading the workflows...", cx, async move {
            let (_, repository) = repo.github()?;
            let found = connect.0(&repository.host)?.startable(&repository, at.as_deref())?;
            Ok::<_, String>((repository, found))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.turn != turn {
                    return;
                }
                this.reading = false;
                match read {
                    Ok((repository, found)) => {
                        this.repository = Some(repository);
                        this.show(found, window, cx);
                    }
                    Err(error) => (this.found, this.error) = (None, Some(error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show(&mut self, found: Startables, window: &mut Window, cx: &mut Context<Self>) {
        if self.branch(cx).is_empty() {
            let at = found.at.clone();
            (self.at).update(cx, |state, cx| state.set_value(at, window, cx));
        }
        let wanted = self.wanted.take();
        let workflows = &found.workflows;
        let is = |workflow: &&Startable| match &self.chosen {
            Some(file) => workflow.file == *file,
            None => wanted.as_ref() == Some(&workflow.name),
        };
        let chosen = workflows.iter().find(is).or(workflows.first());
        self.chosen = chosen.map(|workflow| workflow.file.clone());
        self.found = Some(found);
        self.make_boxes(window, cx);
    }

    /// The workflow chosen.
    pub fn workflow(&self) -> Option<&Startable> {
        let file = self.chosen.as_ref()?;
        let mut workflows = self.found.as_ref()?.workflows.iter();
        workflows.find(|workflow| workflow.file == *file)
    }

    pub fn choose(&mut self, file: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.chosen = Some(file.to_owned());
        self.error = None;
        self.make_boxes(window, cx);
        cx.notify();
    }

    /// Takes `value` for the input `name`, one that is not typed.
    pub fn pick(&mut self, name: &str, value: String, cx: &mut Context<Self>) {
        self.picked.insert(name.to_owned(), value);
        cx.notify();
    }

    /// The values to choose from for `input`; `None` for one that is typed.
    fn choices(&self, input: &StartInput) -> Option<Vec<String>> {
        match input.kind() {
            InputKind::Choice => Some(input.options.clone()),
            InputKind::Environment => (self.found.as_ref())
                .map(|found| found.environments.clone())
                .filter(|environments| !environments.is_empty()),
            _ => None,
        }
    }

    /// Makes a box for each input of the workflow chosen that is typed and has none yet. One that
    /// was not typed in since it was filled in takes the default of this workflow's input.
    fn make_boxes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let inputs = self.workflow().map(|w| w.inputs.clone());
        for input in inputs.unwrap_or_default() {
            let typed = input.kind() != InputKind::Check && self.choices(&input).is_none();
            if !typed {
                continue;
            }
            let value = input.default.clone().unwrap_or_default();
            if let Some(state) = self.typed.get(&input.name) {
                if self.given.get(&input.name).map(String::as_str) == Some(&*state.read(cx).value())
                {
                    state.update(cx, |state, cx| state.set_value(value.clone(), window, cx));
                    self.given.insert(input.name, value);
                }
                continue;
            }
            self.given.insert(input.name.clone(), value.clone());
            let state = cx.new(|cx| InputState::new(window, cx).default_value(value));
            cx.subscribe_in(&state, window, |this, _, event, _, cx| {
                let sent = matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: true,
                        ..
                    }
                );
                if sent {
                    this.start(cx);
                }
            })
            .detach();
            self.typed.insert(input.name, state);
        }
    }

    /// Whether none of the choices can be chosen for `input`: a choice with a default has to be one
    /// of its options.
    fn takes_none(input: &StartInput) -> bool {
        let default = input
            .default
            .as_ref()
            .is_some_and(|value| !value.is_empty());
        !input.required && !(input.kind() == InputKind::Choice && default)
    }

    /// What `input` is given: `None` for GitHub to take its default.
    fn value(&self, input: &StartInput, cx: &Context<Self>) -> Option<String> {
        let picked = self.picked.get(&input.name);
        let default = input.default.clone().filter(|value| !value.is_empty());
        if input.kind() == InputKind::Check {
            let on = picked
                .or(default.as_ref())
                .is_some_and(|value| value == "true");
            return Some(on.to_string());
        }
        if let Some(choices) = self.choices(input) {
            // One of another workflow's input of this name may not be among them.
            let is = |value: &&String| match value.is_empty() {
                true => Self::takes_none(input),
                false => choices.contains(value),
            };
            let picked = picked.filter(is).cloned();
            let first = || choices.first().filter(|_| input.required).cloned();
            return picked.or(default).or_else(first);
        }
        let typed = self.typed.get(&input.name)?.read(cx).value().to_string();
        (!typed.is_empty() || default.is_some()).then_some(typed)
    }

    /// Starts the workflow chosen, unless something it requires is left out, or another branch was
    /// written, whose workflows and inputs are read first.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        if self.sending || self.reading || self.moved(cx) {
            return;
        }
        let (Some(workflow), Some(repository)) = (self.workflow(), self.repository.clone()) else {
            return;
        };
        let given = |input: &StartInput| self.value(input, cx).filter(|value| !value.is_empty());
        let lacks = (workflow.inputs.iter()).find(|i| i.required && given(i).is_none());
        cx.notify();
        if let Some(input) = lacks {
            self.error = Some(format!("{} is required", input.name));
            return;
        }
        let inputs: Vec<(String, String)> = (workflow.inputs.iter())
            .filter_map(|input| Some((input.name.clone(), self.value(input, cx)?)))
            .collect();
        let (file, name) = (workflow.file.clone(), workflow.name.clone());
        let at = self.branch(cx);
        (self.sending, self.error) = (true, None);
        let connect = cx.default_global::<GitHub>().clone();
        let sent = crate::busy::change("Starting the workflow...", cx, async move {
            connect.0(&repository.host)?.start_workflow(&repository, &file, &at, &inputs)
        });
        // It goes on when the form is closed, and is told of all the same.
        let form = cx.entity();
        cx.spawn(async move |_, cx| {
            let sent = sent.await;
            form.update(cx, |this, cx| {
                this.sending = false;
                match sent {
                    Ok(run) => cx.emit(StartEvent::Started {
                        workflow: name,
                        run,
                    }),
                    Err(error) => {
                        let lost = outbox::lost("the workflow may have been started", &error);
                        let error = lost.unwrap_or(error);
                        this.error = Some(error.clone());
                        cx.emit(StartEvent::Failed(error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A button showing `value` that lists `choices`, each what it is called and what it gives.
    fn select(
        &self,
        id: String,
        value: String,
        choices: Vec<(String, String)>,
        pick: impl Fn(&mut Self, &str, &mut Window, &mut Context<Self>) + Clone + 'static,
        cx: &Context<Self>,
    ) -> AnyElement {
        let view = cx.entity().downgrade();
        let named = id.clone();
        let button = Button::new(SharedString::from(id))
            .outline()
            .small()
            .label(value.clone())
            .dropdown_caret(true)
            .disabled(self.sending)
            .dropdown_menu(move |menu, _, _| {
                let menu = menu.scrollable(true).max_h(gpui::px(320.));
                choices.iter().fold(menu, |menu, (label, gives)| {
                    let (view, pick, gives) = (view.clone(), pick.clone(), gives.clone());
                    let item = PopupMenuItem::new(label.clone()).checked(*label == value);
                    menu.item(item.on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| pick(this, &gives, window, cx));
                    }))
                })
            });
        (h_flex().debug_selector(move || named.clone()).child(button)).into_any_element()
    }

    fn field(&self, input: &StartInput, cx: &Context<Self>) -> AnyElement {
        const NONE: &str = "None";
        let name = input.name.clone();
        let id = format!("start-input-{name}");
        let said = (input
            .description
            .clone()
            .filter(|said| !said.trim().is_empty()))
        .unwrap_or_else(|| name.clone());
        if input.kind() == InputKind::Check {
            let on = self.value(input, cx).as_deref() == Some("true");
            let selector = id.clone();
            let check = Checkbox::new(SharedString::from(id))
                .checked(on)
                .disabled(self.sending)
                .label(said)
                .on_click(cx.listener(move |this, on: &bool, _, cx| {
                    this.pick(&name, on.to_string(), cx);
                }));
            return (h_flex()
                .debug_selector(move || selector.clone())
                .child(check))
            .into_any_element();
        }
        let label = match input.required {
            true => format!("{said} (required)"),
            false => said,
        };
        let control = match (self.choices(input), self.typed.get(&name)) {
            (Some(choices), _) => {
                let none = Self::takes_none(input).then(|| (NONE.to_owned(), String::new()));
                let choices = choices.into_iter().map(|choice| (choice.clone(), choice));
                let value = self.value(input, cx).filter(|value| !value.is_empty());
                self.select(
                    id,
                    value.unwrap_or_else(|| NONE.into()),
                    none.into_iter().chain(choices).collect(),
                    move |this, value, _, cx| this.pick(&name, value.to_owned(), cx),
                    cx,
                )
            }
            (None, Some(state)) => (div().debug_selector(move || id.clone()))
                .child(Input::new(state).small().disabled(self.sending))
                .into_any_element(),
            (None, None) => div().into_any_element(),
        };
        labelled(label, control, cx)
    }
}

/// `control` under what it is for.
fn labelled(label: String, control: AnyElement, cx: &gpui::App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let label = div().text_xs().text_color(muted).child(label);
    (v_flex().gap_1().child(label).child(control)).into_any_element()
}

impl Render for StartForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let none = self.found.as_ref().and_then(|found| {
            Some(match (found.allowed, found.workflows.is_empty()) {
                (false, _) => "You need write access to run its workflows.".to_owned(),
                (true, true) => format!(
                    "No workflow can be started by hand from {}: one needs `workflow_dispatch` \
                     among its events.",
                    found.at
                ),
                (true, false) => return None,
            })
        });
        let workflow = self.workflow().filter(|_| none.is_none());
        let which = workflow.map(|workflow| {
            let found = self.found.iter().flat_map(|found| &found.workflows);
            let choices = found.map(|w| (w.name.clone(), w.file.clone())).collect();
            let id = "start-workflow".to_owned();
            let select = self.select(id, workflow.name.clone(), choices, Self::choose, cx);
            labelled("Workflow".into(), select, cx)
        });
        let inputs = workflow.map(|w| w.inputs.iter().map(|i| self.field(i, cx)));
        let inputs: Vec<_> = inputs.into_iter().flatten().collect();
        let at = (div().debug_selector(|| "start-at".into()))
            .child(Input::new(&self.at).small().disabled(self.sending));
        let at = labelled("Branch or tag".into(), at.into_any_element(), cx);
        let waits = self.found.is_none() && self.reading;
        let again = (self.found.is_none() && !self.reading).then(|| {
            Button::new("start-again")
                .ghost()
                .xsmall()
                .label("Try Again")
                .debug_selector(|| "start-again".into())
                .on_click(cx.listener(|this, _, window, cx| this.read(window, cx)))
        });
        let error = self.error.as_deref().map(|error| {
            (div().debug_selector(|| "start-error".into())).child(crate::sign_in::error_line(
                "start-sign-in",
                error,
                None,
                cx,
            ))
        });
        let run = Button::new("start-run")
            .primary()
            .small()
            .label(if self.sending { "Starting..." } else { "Run" })
            .loading(self.sending || self.reading)
            .disabled((workflow.is_none() && !self.moved(cx)) || self.sending || self.reading)
            .debug_selector(|| "start-run".into())
            .on_click(cx.listener(|this, _, window, cx| match this.moved(cx) {
                true => this.read(window, cx),
                false => this.start(cx),
            }));
        let cancel = Button::new("start-close")
            .ghost()
            .small()
            .label("Cancel")
            .debug_selector(|| "start-close".into())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(StartEvent::Closed)));
        v_flex()
            .debug_selector(|| "start-form".into())
            .p_2()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(border)
            .child(div().text_sm().font_semibold().child("Run a workflow"))
            .children(which)
            .child(at)
            .when(waits, |d| {
                d.child(crate::busy::placeholder("start-reading", 2))
            })
            .children(none.map(|none| {
                (div().debug_selector(|| "start-none".into()))
                    .text_xs()
                    .text_color(muted)
                    .child(none)
            }))
            .children(inputs)
            .children(error)
            .children(again.map(|again| h_flex().child(again)))
            .child(h_flex().gap_2().child(run).child(cancel))
    }
}
