//! Completing `@name` and `#number` in a Markdown box (REVIEW-5): the people of the pull
//! request or issue the box is on, then those GitHub offers to assign, and the pull requests
//! and issues listed or shown of its repository.

use std::collections::{BTreeMap, HashMap, HashSet};

use detente_core::github::{Event, Issue, PullRequest, Repository, TimelineItem};
use gpui::component::input::{Enter, Escape, IndentInline, MoveDown, MoveUp, TextareaState};
use gpui::component::{ActiveTheme, v_flex};
use gpui::{
    AnyElement, App, Div, ElementId, Entity, Focusable, Global, MouseButton, Window, div,
    prelude::*,
};

use crate::diff::GitHub;

/// How many are offered at once.
const SHOWN: usize = 8;

/// What a word being typed names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Name,
    Number,
}

/// The `@` or `#` word the cursor, a byte of `text`, is at the end of: where it starts, its
/// kind, and what is typed after the sign. The sign is at the start of the text or after a
/// space, with something typed after it.
fn word_at(text: &str, cursor: usize) -> Option<(usize, Kind, &str)> {
    let (before, after) = text.split_at_checked(cursor)?;
    if after.starts_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let start = (before.char_indices().rev())
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(at, c)| at + c.len_utf8());
    let mut typed = before[start..].chars();
    let kind = match typed.next()? {
        '@' => Kind::Name,
        '#' => Kind::Number,
        _ => return None,
    };
    let typed = typed.as_str();
    (!typed.is_empty()).then_some((start, kind, typed))
}

/// One offered: what its row says, and what takes the word's place.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Choice {
    label: String,
    insert: String,
}

/// The names matching `typed`: those starting with it before those containing it, and in
/// each, `people` before `users`.
fn names(people: &[String], users: &[String], typed: &str) -> Vec<Choice> {
    let typed = typed.to_lowercase();
    let mut taken = HashSet::new();
    let mut found = Vec::new();
    for starting in [true, false] {
        for name in people.iter().chain(users) {
            let lower = name.to_lowercase();
            let matches = match starting {
                true => lower.starts_with(&typed),
                false => lower.contains(&typed),
            };
            if matches && taken.insert(lower) {
                found.push(Choice {
                    label: name.clone(),
                    insert: format!("@{name} "),
                });
            }
        }
    }
    found.truncate(SHOWN);
    found
}

/// The pull requests and issues matching `typed`, newest first: those whose number starts
/// with it, then those whose title contains it.
fn numbers(items: &BTreeMap<u64, String>, typed: &str) -> Vec<Choice> {
    let lower = typed.to_lowercase();
    let number_starts = |number: &u64| number.to_string().starts_with(typed);
    let by_number = items.iter().rev().filter(|(n, _)| number_starts(n));
    let by_title = (items.iter().rev())
        .filter(|(n, title)| !number_starts(n) && title.to_lowercase().contains(&lower));
    (by_number.chain(by_title))
        .take(SHOWN)
        .map(|(number, title)| Choice {
            label: format!("#{number} {title}"),
            insert: format!("#{number} "),
        })
        .collect()
}

/// What is known of one repository.
#[derive(Default)]
struct OfRepository {
    /// Pull requests and issues listed or shown, by number: their titles.
    items: BTreeMap<u64, String>,
    /// The people of each pull request or issue shown, by its number.
    people: HashMap<u64, Vec<String>>,
    /// The users GitHub offers to assign, once read.
    users: Option<Vec<String>>,
    /// Whether they are being read.
    reading: bool,
}

/// What completion offers, by repository (in lowercase). An app global.
#[derive(Default)]
struct Known(HashMap<String, OfRepository>);

impl Global for Known {}

fn of<'a>(repository: &Repository, cx: &'a mut App) -> &'a mut OfRepository {
    let key = repository.to_string().to_lowercase();
    cx.default_global::<Known>().0.entry(key).or_default()
}

/// The repository a page of GitHub's is of, and the pull request's or issue's number when it
/// is one's: `https://HOST/OWNER/NAME/pull/N`.
pub(crate) fn place(page: &str) -> Option<(Repository, Option<u64>)> {
    let mut parts = page.strip_prefix("https://")?.split('/');
    let host = parts.next().filter(|part| !part.is_empty())?;
    let owner = parts.next().filter(|part| !part.is_empty())?;
    let name = parts.next().filter(|part| !part.is_empty())?;
    let number = parts.nth(1).and_then(|part| part.parse().ok());
    let mut repository = Repository::new(owner, name);
    repository.host = host.to_ascii_lowercase();
    Some((repository, number))
}

/// Keeps pull requests and issues of `repository` to offer for `#`, as (number, title).
pub(crate) fn listed<'a>(
    repository: &Repository,
    items: impl IntoIterator<Item = (u64, &'a str)>,
    cx: &mut App,
) {
    let known = of(repository, cx);
    for (number, title) in items {
        known.items.insert(number, title.to_owned());
    }
}

/// Keeps what a shown pull request or issue offers: itself, and its people.
fn shown(url: &str, title: &str, people: Vec<String>, cx: &mut App) {
    let Some((repository, Some(number))) = place(url) else {
        return;
    };
    let known = of(&repository, cx);
    known.items.insert(number, title.to_owned());
    known.people.insert(number, people);
}

/// Who wrote or reviewed on `timeline`; a commit's author is a name, not a login.
fn actors(timeline: &[TimelineItem]) -> impl Iterator<Item = &String> {
    (timeline.iter())
        .filter(|item| matches!(item.event, Event::Review { .. } | Event::Comment { .. }))
        .filter_map(|item| item.actor.as_ref())
}

/// The logins among `names`, each once: a team's name can have spaces.
fn logins<'a>(names: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut taken = HashSet::new();
    names
        .filter(|name| !name.contains(char::is_whitespace))
        .filter(|name| taken.insert(name.to_lowercase()))
        .cloned()
        .collect()
}

/// Keeps what pull request `pull` offers.
pub(crate) fn shown_pull(pull: &PullRequest, cx: &mut App) {
    let reviewers = pull.reviewers.iter().map(|reviewer| &reviewer.name);
    let commenters = (pull.threads.iter())
        .flat_map(|thread| &thread.comments)
        .filter_map(|comment| comment.author.as_ref());
    let people = logins(
        (pull.author.iter())
            .chain(reviewers)
            .chain(commenters)
            .chain(actors(&pull.timeline)),
    );
    shown(&pull.url, &pull.title, people, cx);
}

/// Keeps what issue `issue` offers.
pub(crate) fn shown_issue(issue: &Issue, cx: &mut App) {
    let people = logins(
        (issue.author.iter())
            .chain(&issue.assignees)
            .chain(actors(&issue.comments)),
    );
    shown(&issue.url, &issue.title, people, cx);
}

/// Reads the users `repository` offers to assign off the UI thread, unless they were read or
/// are being read.
fn read_users(repository: Repository, cx: &mut App) {
    let known = of(&repository, cx);
    if known.users.is_some() || known.reading {
        return;
    }
    known.reading = true;
    let connect = cx.default_global::<GitHub>().clone();
    let asked = repository.clone();
    let read =
        cx.background_spawn(async move { connect.0(&asked.host)?.assignable_users(&asked, "") });
    cx.spawn(async move |cx| {
        let read = read.await;
        cx.update(|cx| {
            let known = of(&repository, cx);
            known.reading = false;
            // One that failed is read again at the next `@`.
            if let Ok(users) = read {
                known.users = Some(users.into_iter().map(|user| user.login).collect());
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

/// Where the list of one box is.
#[derive(Default)]
struct Completing {
    /// Where the word being completed starts, and what is typed of it.
    word: Option<(usize, String)>,
    /// The row the keys are at.
    selected: usize,
    /// The start of the word whose list escape closed.
    dismissed: Option<usize>,
}

/// Puts `insert` in place of the word at the cursor of `state`.
fn put(state: &Entity<TextareaState>, insert: &str, window: &mut Window, cx: &mut App) {
    state.update(cx, |state, cx| {
        let text = state.value();
        let cursor = state.cursor();
        let Some((start, ..)) = word_at(&text, cursor) else {
            return;
        };
        // A space already there is the one the inserted text ends with.
        let end = cursor + usize::from(text[cursor..].starts_with(' '));
        state.set_selected_range(start..end, cx);
        state.replace(insert.to_owned(), window, cx);
    });
}

/// `area`, the text area of the box `name` on `page`, with the list completing the word at
/// its cursor under it while `writing`. Up, down, enter, tab, and escape act on the list only
/// while it shows.
pub(crate) fn completing(
    area: AnyElement,
    name: &'static str,
    state: &Entity<TextareaState>,
    page: &str,
    writing: bool,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let id = state.entity_id();
    let key = ElementId::Name(format!("completing-{id}").into());
    let completing = window.use_keyed_state(key, cx, |_, _| Completing::default());
    let focused = writing && state.focus_handle(cx).is_focused(window);
    let (text, cursor) = {
        let state = state.read(cx);
        (state.value(), state.cursor())
    };
    let word = focused.then(|| word_at(&text, cursor)).flatten();
    let at = place(page);

    let new = completing.update(cx, |completing, _| {
        let now = word.map(|(start, _, typed)| (start, typed.to_owned()));
        if completing.word == now {
            return false;
        }
        let start = now.as_ref().map(|word| word.0);
        let new = completing.word.as_ref().map(|word| word.0) != start;
        if completing.dismissed != start {
            completing.dismissed = None;
        }
        completing.word = now;
        completing.selected = 0;
        new
    });
    if new && let (Some((_, Kind::Name, _)), Some((repository, _))) = (word, &at) {
        read_users(repository.clone(), cx);
    }

    let choices = match (word, &at) {
        (Some((start, kind, typed)), Some((repository, number)))
            if completing.read(cx).dismissed != Some(start) =>
        {
            let known = of(repository, cx);
            match kind {
                Kind::Name => {
                    let people = number.and_then(|number| known.people.get(&number));
                    names(
                        people.map_or(&[], Vec::as_slice),
                        known.users.as_deref().unwrap_or_default(),
                        typed,
                    )
                }
                Kind::Number => numbers(&known.items, typed),
            }
        }
        _ => Vec::new(),
    };
    let below = v_flex().gap_1().child(area);
    if choices.is_empty() {
        return below;
    }

    let count = choices.len();
    let selected = completing.read(cx).selected.min(count - 1);
    let chosen = choices[selected].insert.clone();
    let step = |by: usize| {
        let completing = completing.clone();
        move |cx: &mut App| {
            cx.stop_propagation();
            completing.update(cx, |completing, cx| {
                completing.selected = (selected + by) % count;
                cx.notify();
            });
        }
    };
    let (up, down) = (step(count - 1), step(1));
    let (tab_state, tab_insert) = (state.clone(), chosen.clone());
    let enter_state = state.clone();
    let dismiss = completing.clone();

    let theme = cx.theme();
    let (border, at_row) = (theme.border, theme.list_hover);
    let rows = choices.into_iter().enumerate().map(|(i, choice)| {
        let state = state.clone();
        div()
            .id(("complete", i))
            .debug_selector(move || format!("complete-{name}-{i}"))
            .px_2()
            .text_sm()
            .truncate()
            .cursor_pointer()
            .when(i == selected, |row| row.bg(at_row))
            .hover(move |row| row.bg(at_row))
            .child(choice.label)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                // The box keeps the focus.
                window.prevent_default();
                cx.stop_propagation();
                put(&state, &choice.insert, window, cx);
            })
    });
    below
        .capture_action(move |_: &MoveUp, _, cx| up(cx))
        .capture_action(move |_: &MoveDown, _, cx| down(cx))
        .capture_action(move |_: &IndentInline, window, cx| {
            cx.stop_propagation();
            put(&tab_state, &tab_insert, window, cx);
        })
        .capture_action(move |enter: &Enter, window, cx| {
            // With a modifier it is the box's own: sending, or a new line.
            if !enter.secondary && !enter.shift {
                cx.stop_propagation();
                put(&enter_state, &chosen, window, cx);
            }
        })
        .capture_action(move |_: &Escape, _, cx| {
            cx.stop_propagation();
            dismiss.update(cx, |completing, cx| {
                completing.dismissed = completing.word.as_ref().map(|word| word.0);
                cx.notify();
            });
        })
        .child(
            v_flex()
                .debug_selector(move || format!("completions-{name}"))
                .py_1()
                .border_1()
                .border_color(border)
                .rounded_md()
                .children(rows),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inserts(choices: Vec<Choice>) -> Vec<String> {
        choices.into_iter().map(|choice| choice.insert).collect()
    }

    #[test]
    fn a_word_is_completed_after_a_sign_at_the_start_or_after_a_space() {
        assert_eq!(word_at("@ad", 3), Some((0, Kind::Name, "ad")));
        assert_eq!(word_at("é @ad", 6), Some((3, Kind::Name, "ad")));
        assert_eq!(word_at("see\n#12 now", 7), Some((4, Kind::Number, "12")));
        assert_eq!(word_at("@ad", 1), None, "nothing typed before the cursor");
        assert_eq!(word_at("@", 1), None, "nothing typed");
        assert_eq!(word_at("a@ad", 4), None, "an address");
        assert_eq!(word_at("@ada", 3), None, "in the middle of the word");
        assert_eq!(word_at("@ad ", 4), None, "after it");
        assert_eq!(word_at("# Title", 7), None, "a heading");
        assert_eq!(word_at("é", 1), None, "not a character's start");
    }

    #[test]
    fn names_of_the_page_come_first_and_beginnings_before_middles() {
        let people = ["bo".to_owned(), "Cabo".to_owned()];
        let users = ["ada", "Bo", "boris"].map(str::to_owned);
        assert_eq!(
            inserts(names(&people, &users, "BO")),
            ["@bo ", "@boris ", "@Cabo "]
        );
        assert_eq!(names(&people, &users, "zed"), []);
        let many: Vec<String> = (0..20).map(|i| format!("bot{i}")).collect();
        assert_eq!(names(&[], &many, "bot").len(), SHOWN);
    }

    #[test]
    fn numbers_match_by_number_then_title_newest_first() {
        let items = [(1, "Fix 1"), (2, "Add a thing"), (12, "Third"), (14, "add")]
            .map(|(n, title)| (n, title.to_owned()))
            .into();
        assert_eq!(inserts(numbers(&items, "1")), ["#14 ", "#12 ", "#1 "]);
        assert_eq!(inserts(numbers(&items, "add")), ["#14 ", "#2 "]);
        assert_eq!(numbers(&items, "12")[0].label, "#12 Third");
    }

    #[test]
    fn a_page_names_its_repository_and_number() {
        let repository = Repository::new("o", "n");
        assert_eq!(
            place("https://github.com/o/n/pull/7"),
            Some((repository.clone(), Some(7)))
        );
        assert_eq!(
            place("https://github.com/o/n/issues/new"),
            Some((repository, None))
        );
        let other = place("https://ghe.example.com/o/n/pull/7").unwrap().0;
        assert_eq!(other.to_string(), "ghe.example.com/o/n");
        assert_eq!(place(""), None);
    }
}
