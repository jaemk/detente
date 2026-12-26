//! The list over the code to choose a place from: definitions, references, what a search
//! everywhere finds, declarations, problems, and code actions, with the lines around the
//! highlighted one beside it. Their files are read off the UI thread, and only the rows in view are
//! drawn, as a name can have thousands of references.

use super::*;
use crate::chrome::PathText;
use crate::excerpt::{self, Colors};
use gpui::assets::IconName;
use gpui::component::Selectable;
use gpui::component::spinner::Spinner;
use gpui::component::tooltip::Tooltip;
use gpui::{
    AnyElement, HighlightStyle, ListSizingBehavior, ScrollStrategy, StyledText,
    UniformListScrollHandle, uniform_list,
};

/// How many files a search everywhere lists over the lines it finds, until all are asked for.
const NAMES: usize = 8;

/// The lines the preview has, as many as the list has rows between these.
const PREVIEW: (usize, usize) = (11, 21);

/// The part of a [`Matching`] that a button turns on and off.
pub(super) type Part = fn(&mut Matching) -> &mut bool;

/// The most of a line that a row shows, in characters.
const LINE: usize = 240;

/// The least of a line that a row beside its preview is taken to have room for, in characters, and
/// the room before it is drawn.
const LEAST: usize = 16;
const ROOM: usize = 60;

/// The height of a row, in rems: all are as high, for the list to know which are in view.
const ROW: f32 = 1.7;

/// What a row of the picker shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    /// The heading of the files whose path matched.
    Names,
    /// The heading of a file's choices: the first of them, and how many there are.
    File(usize, usize),
    Choice(usize),
}

/// What the picker keeps of its choices to draw them.
#[derive(Default)]
pub(super) struct Listed {
    /// Which list this is: what is read for another is dropped.
    id: u64,
    rows: Vec<Row>,
    scroll: UniformListScrollHandle,
    /// The texts of the choices' files.
    texts: HashMap<PathBuf, Arc<str>>,
    colors: Colors,
    /// The characters of the longest line number.
    digits: usize,
    /// Where the name starts in each choice's label, for declarations.
    names_at: Vec<usize>,
    /// How severe each problem listed is, whose label starts with it.
    pub(super) severities: Vec<Option<lsp_types::DiagnosticSeverity>>,
    /// Files whose path matched that are not listed.
    left: Vec<PathBuf>,
    /// What the choices are, `references to x`, when they are to be gone through once the list is
    /// closed (`NextResult`).
    pub(super) what: Option<String>,
}

/// What a search everywhere found, and the texts of the files it lists.
pub(super) struct Searched {
    found: detente_core::navigate::Found,
    left: Vec<PathBuf>,
    texts: Texts,
}

/// Where the files of a picker's choices are read: as going to them shows them, so the shown one
/// and those left with unsaved edits have the editor's text.
pub(super) struct Files {
    repo: Repo,
    rev: Option<String>,
    /// The file shown.
    shown: PathBuf,
    edited: HashMap<PathBuf, String>,
    /// How much of a line a row has room for, about, in characters.
    room: usize,
}

/// The files of a picker's choices as read, and each choice's line.
pub(super) struct Texts {
    previews: Vec<String>,
    texts: HashMap<PathBuf, Arc<str>>,
}

impl Files {
    /// Reads the files of `choices`.
    pub(super) fn read(mut self, choices: &[Location]) -> Texts {
        let mut paths: Vec<&PathBuf> = choices.iter().map(|c| &c.path).collect();
        paths.sort();
        paths.dedup();
        let (edited, others): (Vec<&PathBuf>, Vec<&PathBuf>) =
            (paths.into_iter()).partition(|path| self.edited.contains_key(*path));
        let others: Vec<PathBuf> = others.into_iter().cloned().collect();
        let read = (self.repo.read_all(self.rev.as_deref(), &others)).unwrap_or_default();
        let edited = (edited.into_iter())
            .filter_map(|path| Some((path.clone(), self.edited.remove(path)?.into())))
            .collect::<Vec<(PathBuf, Arc<str>)>>();
        let texts: HashMap<PathBuf, Arc<str>> = (others.into_iter().zip(read))
            .filter_map(|(path, text)| Some((path, text?.into())))
            .chain(edited)
            .collect();
        // Each file's lines are told apart once, as many choices can be in it.
        let lines: HashMap<&Path, Vec<&str>> = (texts.iter())
            .map(|(path, text)| (path.as_path(), text.lines().collect()))
            .collect();
        let previews = (choices.iter())
            .map(|c| {
                let line = lines.get(c.path.as_path()).and_then(|l| l.get(c.line));
                line.map_or_else(String::new, |line| brief(line, c.column, self.room))
            })
            .collect();
        drop(lines);
        Texts { previews, texts }
    }

    /// Runs a search for `query` in the files of `within`, reading the files it lists: lines of
    /// the files nearest to the shown one come first.
    pub(super) fn find(
        self,
        query: &str,
        matching: Matching,
        within: &Within,
    ) -> Result<Searched, Error> {
        let rev = self.rev.as_deref();
        let within = within.clone().near(&self.shown);
        let mut found = (self.repo).find(rev, query, matching, &within, FIND_LIMIT)?;
        // Many names would leave the lines out of view.
        let left = match found.text.is_empty() || found.files.len() <= NAMES + 2 {
            true => Vec::new(),
            false => found.files.split_off(NAMES),
        };
        Ok(self.searched(found, left))
    }

    /// Finds the lines holding `query` as `matching` has it in the files of `within`, reading
    /// them, in the order of [`Self::find`].
    pub(super) fn find_lines(
        self,
        query: &str,
        matching: Matching,
        within: &Within,
    ) -> Result<Searched, Error> {
        let matcher = Matcher::new(query, matching)?;
        let lines = matcher.map(|matcher| {
            let rev = self.rev.as_deref();
            let within = within.clone().near(&self.shown);
            (self.repo).lines_matching(rev, &matcher, &within, FIND_LIMIT)
        });
        let found = detente_core::navigate::Found {
            text: lines.transpose()?.unwrap_or_default(),
            ..Default::default()
        };
        Ok(self.searched(found, Vec::new()))
    }

    fn searched(self, found: detente_core::navigate::Found, left: Vec<PathBuf>) -> Searched {
        let places: Vec<Location> = places(&found.files).chain(found.text.clone()).collect();
        let texts = self.read(&places);
        Searched { found, left, texts }
    }
}

/// `line` as a row with room for `room` characters shows it: without the space around it, and from
/// shortly before `column` when that would be out of view, or at the end of it.
fn brief(line: &str, column: usize, room: usize) -> String {
    let trimmed = line.trim();
    let indent = line.chars().take_while(|c| c.is_whitespace()).count();
    let at = column.saturating_sub(indent);
    let before = room / 3;
    if at <= room - room / 4 {
        return trimmed.chars().take(LINE).collect();
    }
    // From the start of a word, when one starts between.
    let word = |c: Option<&char>| c.is_some_and(|c| detente_core::navigate::is_word(*c));
    let lead: Vec<char> = (trimmed.chars().skip(at - before - 1).take(before + 1)).collect();
    let starts = |n: &usize| word(lead.get(*n)) && !word(lead.get(n - 1));
    let from = at - before - 1 + (1..lead.len()).find(starts).unwrap_or(1);
    let shown = trimmed.chars().skip(from).take(LINE);
    "...".chars().chain(shown).collect()
}

/// The start of each of `files`.
fn places(files: &[PathBuf]) -> impl Iterator<Item = Location> + '_ {
    files.iter().map(|path| Location {
        path: path.clone(),
        line: 0,
        column: 0,
    })
}

/// The name of file `path` and its directory, if it is in one.
fn parts(path: &Path) -> (String, Option<String>) {
    let name = path.file_name().unwrap_or(path.as_os_str());
    let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty());
    (
        name.to_string_lossy().into_owned(),
        dir.map(|dir| dir.display().to_string()),
    )
}

/// The buttons choosing what counts as a match, `now`, each with its key in `context`. `change` is
/// given the part to turn on or off.
pub(super) fn matching_part(
    mut now: Matching,
    context: &'static str,
    change: fn(&mut CodeView, Part, &mut Window, &mut Context<CodeView>),
    cx: &mut Context<CodeView>,
) -> impl IntoElement + use<> {
    let mut part = |id: &'static str, icon: IconName, says, action: &dyn gpui::Action, of: Part| {
        let button = Button::new(id).debug_selector(move || id.into());
        (match *of(&mut now) {
            true => button.outline().selected(true),
            false => button.ghost(),
        })
        .small()
        .icon(icon)
        // Tab goes from box to box.
        .tab_stop(false)
        .tooltip_with_action(says, action, Some(context))
        .on_click(cx.listener(move |this, _, window, cx| change(this, of, window, cx)))
    };
    let (case, word) = (IconName::CaseSensitive, IconName::WholeWord);
    h_flex()
        .flex_none()
        .gap_0p5()
        .child(part(
            "match-case",
            case,
            "Match Case",
            &crate::MatchCase,
            |m| &mut m.case,
        ))
        .child(part(
            "match-word",
            word,
            "Match Whole Word",
            &crate::MatchWholeWord,
            |m| &mut m.word,
        ))
        .child(part(
            "match-expression",
            IconName::Regex,
            "Regular Expression",
            &crate::MatchExpression,
            |m| &mut m.regex,
        ))
}

impl CodeView {
    /// Whether choice `ix` is a file found by its name, and not a line of one.
    pub(super) fn names_file(&self, ix: usize) -> bool {
        self.finding && ix < self.name_matches
    }

    /// The box of the files to look in.
    pub(super) fn within_part(&self, muted: Hsla) -> impl IntoElement + use<> {
        h_flex()
            .id("picker-within")
            .debug_selector(|| "picker-within".into())
            .min_w_0()
            .gap_2()
            .child(div().text_xs().text_color(muted).child("in"))
            .child(
                (div().w(px(220.)).min_w_0())
                    .child(Input::new(&self.within_box).small().cleanable(true)),
            )
            .tooltip(|window, cx| {
                let says = "Folders, files, or patterns to look in, with commas between them. \
                            One starting with ! is left out.";
                Tooltip::new(says).build(window, cx)
            })
    }

    /// Where the picker reads its files.
    pub(super) fn files(&self, cx: &App) -> Files {
        let mut edited: HashMap<PathBuf, String> = (self.unsaved.iter())
            .map(|(path, (_, text))| (path.clone(), text.clone()))
            .collect();
        let shown = self.editor.read(cx).text().to_string();
        edited.insert(self.location.path.clone(), shown);
        Files {
            repo: self.repo.clone(),
            rev: self.rev.clone(),
            shown: self.location.path.clone(),
            edited,
            room: self.room(cx),
        }
    }

    /// How much of a line a row beside its preview has room for, about, in characters: half the
    /// editor's width, less its number and the space around both.
    fn room(&self, cx: &App) -> usize {
        let width = self.editor.read(cx).input_bounds().size.width;
        if width <= px(0.) {
            return ROOM;
        }
        let ems = width / cx.theme().font_size / 2. - 5.;
        ((ems / 0.6) as usize).max(LEAST)
    }

    /// Empties the picker.
    pub(super) fn clear_choices(&mut self) {
        self.listed.id += 1;
        self.found = None;
        self.find_error = None;
        self.choices.clear();
        self.previews.clear();
        self.actions.clear();
        self.offered = None;
        self.chosen = 0;
        self.name_matches = 0;
        self.listed.rows.clear();
        self.listed.texts.clear();
        self.listed.names_at.clear();
        self.listed.severities.clear();
        self.listed.left.clear();
        self.listed.what = None;
    }

    /// Lists `choices` in the picker, highlighting the first, each with its label in `labels`,
    /// else its line once that is read.
    pub(super) fn list(
        &mut self,
        choices: Vec<Location>,
        labels: Option<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        self.close_hover(cx);
        self.clear_choices();
        self.choices = choices;
        let labeled = labels.is_some();
        self.previews = labels.unwrap_or_default();
        self.lay_choices(cx);
        self.read_choices(!labeled, cx);
    }

    /// Reads the files of the choices listed, and with `previews` their lines, off the UI thread.
    fn read_choices(&mut self, previews: bool, cx: &mut Context<Self>) {
        let (files, choices, id) = (self.files(cx), self.choices.clone(), self.listed.id);
        let read = cx.background_spawn(async move { files.read(&choices) });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                if this.listed.id != id {
                    return;
                }
                this.listed.texts = read.texts;
                if previews {
                    this.previews = read.previews;
                }
                this.color_choice(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Lists what a search everywhere for `query` found.
    pub(super) fn list_found(
        &mut self,
        searched: Searched,
        query: &str,
        matching: Matching,
        cx: &mut Context<Self>,
    ) {
        let Searched { found, left, texts } = searched;
        self.clear_choices();
        let in_files = (found.text.iter().map(|l| &l.path))
            .collect::<std::collections::HashSet<_>>()
            .len();
        let (files, lines) = (found.files.len() + left.len(), found.text.len());
        self.choices_title = match self.replacing {
            true => super::replace::summary(lines, in_files, FIND_LIMIT),
            false => find_summary(files, lines, in_files, FIND_LIMIT),
        };
        self.found_query = query.to_owned();
        self.found_word = false;
        let matching = match self.replacing {
            true => matching,
            false => matching.smart(query),
        };
        self.found = Matcher::new(query, matching).ok().flatten();
        self.name_matches = found.files.len();
        self.choices = places(&found.files).chain(found.text).collect();
        self.previews = texts.previews;
        self.listed.texts = texts.texts;
        self.listed.left = left;
        self.listed.what = (!self.replacing).then(|| format!("lines with {query}"));
        self.lay_choices(cx);
    }

    /// Lists the declarations `found`, best first, each with its kind and name.
    pub(super) fn list_symbols(&mut self, found: Vec<Declared>, cx: &mut Context<Self>) {
        let labels = (found.iter())
            .map(|d| format!("{} {}", d.kind, d.name))
            .collect();
        let names_at = found.iter().map(|d| d.kind.len() + 1).collect();
        self.list(found.into_iter().map(|d| d.at).collect(), Some(labels), cx);
        self.listed.names_at = names_at;
    }

    /// Lists the outline's declarations whose name holds `query` (each character in order,
    /// case ignored), each with its kind and name indented by its depth.
    pub(super) fn list_outline(&mut self, query: &str, cx: &mut Context<Self>) {
        let query = query.to_lowercase();
        let holds = |name: &str| {
            query.is_empty()
                || detente_core::navigate::subsequence_spread(&name.to_lowercase(), &query)
                    .is_some()
        };
        let shown: Vec<_> = (self.outline.iter().filter(|s| holds(&s.name)))
            .cloned()
            .collect();
        let path = self.location.path.clone();
        self.clear_choices();
        self.previews = (shown.iter())
            .map(|s| format!("{}{} {}", "  ".repeat(s.depth), s.kind, s.name))
            .collect();
        self.listed.names_at = (shown.iter())
            .map(|s| 2 * s.depth + s.kind.len() + 1)
            .collect();
        self.choices = (shown.iter())
            .map(|s| Location {
                path: path.clone(),
                line: s.line,
                column: s.column,
            })
            .collect();
        let text = self.editor.read(cx).text().to_string();
        self.listed.texts.insert(path, text.into());
        let all = crate::activity::counted(self.outline.len(), "declaration");
        self.choices_title = match self.choices.len() {
            n if n == self.outline.len() => format!("Outline: {all}"),
            n => format!("Outline: {n} of {all}"),
        };
        self.lay_choices(cx);
    }

    /// Lists every file whose path matched the search everywhere.
    pub fn list_all_names(&mut self, cx: &mut Context<Self>) {
        let left = std::mem::take(&mut self.listed.left);
        let at = self.name_matches;
        self.name_matches += left.len();
        if self.chosen >= at {
            self.chosen += left.len();
        }
        self.previews
            .splice(at..at, left.iter().map(|_| String::new()));
        self.choices.splice(at..at, places(&left));
        self.lay_rows();
        self.read_choices(true, cx);
        cx.notify();
    }

    /// How many files whose path matched the search everywhere are not listed.
    pub fn names_left(&self) -> usize {
        self.listed.left.len()
    }

    /// Lays out the choices' rows, from the top, once they are new.
    pub(super) fn lay_choices(&mut self, cx: &mut Context<Self>) {
        self.lay_rows();
        self.listed.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.color_choice(cx);
        cx.notify();
    }

    /// Declarations and code actions are a row each. The others go under their files, which come in
    /// the order of their first.
    fn lay_rows(&mut self) {
        let choices = &self.choices;
        let plain = self.outlining || self.symboling || !self.actions.is_empty();
        let mut rows = Vec::with_capacity(choices.len());
        for (i, choice) in choices.iter().enumerate() {
            let same = |other: &Location| other.path == choice.path;
            match i.checked_sub(self.name_matches) {
                _ if plain => {}
                None if i == 0 => rows.push(Row::Names),
                None => {}
                Some(nth) if nth > 0 && same(&choices[i - 1]) => {}
                Some(_) => {
                    let count = choices[i..].iter().take_while(|c| same(c)).count();
                    rows.push(Row::File(i, count));
                }
            }
            rows.push(Row::Choice(i));
        }
        self.listed.rows = rows;
        self.listed.digits = match plain && !self.outlining {
            true => 0,
            false => (self.name_matches..self.choices.len())
                .map(|i| self.number_of(i).len())
                .max()
                .unwrap_or(0),
        };
    }

    /// Moves the highlighted choice by `by`, wrapping around.
    pub fn move_choice(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.choices.len() as isize;
        if n > 0 {
            let to = (self.chosen as isize + by).rem_euclid(n) as usize;
            self.show_choice(to, ScrollStrategy::Nearest, cx);
        }
    }

    /// Highlights choice `ix`, in view as `strategy` has it.
    pub(super) fn show_choice(
        &mut self,
        ix: usize,
        strategy: ScrollStrategy,
        cx: &mut Context<Self>,
    ) {
        let up = ix < self.chosen;
        self.chosen = ix;
        let rows = &self.listed.rows;
        if let Some(at) = rows.iter().position(|row| *row == Row::Choice(ix)) {
            // Going up to the first under a heading shows the heading too.
            let headed = up && at > 0 && !matches!(rows[at - 1], Row::Choice(_));
            let scroll = &self.listed.scroll;
            scroll.scroll_to_item(at - usize::from(headed), strategy);
        }
        self.color_choice(cx);
        cx.notify();
    }

    /// Reads the highlighted choice's file for its syntax colors.
    fn color_choice(&mut self, cx: &mut Context<Self>) {
        let Listed { texts, colors, .. } = &mut self.listed;
        let chosen = self.choices.get(self.chosen);
        if let Some((path, text)) = chosen.and_then(|to| texts.get_key_value(&to.path)) {
            colors.read(
                path,
                text,
                |this: &mut Self| Some(&mut this.listed.colors),
                cx,
            );
        }
    }

    /// The lines of the highlighted choice's file that the preview shows, numbered from 1.
    pub fn choice_lines(&self) -> Vec<(usize, &str)> {
        let Some((to, text)) = self.choice_text() else {
            return Vec::new();
        };
        excerpt::around(text, self.preview_of(to.line))
            .into_iter()
            .map(|(number, bytes)| (number, &text[bytes]))
            .collect()
    }

    fn choice_text(&self) -> Option<(&Location, &Arc<str>)> {
        let to = self.choices.get(self.chosen)?;
        Some((to, self.listed.texts.get(&to.path)?))
    }

    fn preview_lines(&self) -> usize {
        self.listed.rows.len().clamp(PREVIEW.0, PREVIEW.1)
    }

    /// What `text` has of the words typed in the search everywhere's box.
    fn name_fills(&self, text: &str) -> Vec<std::ops::Range<usize>> {
        if let Some(found) = &self.found
            && (self.matching.word || self.matching.regex)
        {
            return found.places(text);
        }
        let mut fills: Vec<_> = (self.found_query.split_whitespace())
            .flat_map(|word| matches_in(text, word))
            .collect();
        fills.sort_by_key(|r| (r.start, r.end));
        fills.dedup_by(|next, last| next.start < last.end);
        fills
    }

    /// Row `row` of the picker.
    fn choice_row(&self, row: Row, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (active, muted, fg) = (theme.list_active, theme.muted_foreground, theme.foreground);
        let fill = HighlightStyle {
            color: Some(fg),
            background_color: Some(theme.warning.opacity(0.25)),
            ..Default::default()
        };
        // A file by its name, then its directory.
        let file = |path: &Path, fills: Vec<std::ops::Range<usize>>| {
            let (name, dir) = parts(path);
            let icon = crate::tree::file_icon(&name);
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_1p5()
                .child(
                    gpui::component::Icon::from(icon)
                        .xsmall()
                        .text_color(muted)
                        .flex_none(),
                )
                .child(
                    div()
                        .flex_none()
                        .max_w(gpui::relative(0.7))
                        .truncate()
                        .child(
                            StyledText::new(name)
                                .with_highlights(fills.into_iter().map(|r| (r, fill))),
                        ),
                )
                .children(dir.map(|dir| {
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::NORMAL)
                        .text_color(muted)
                        .truncate_path()
                        .child(dir)
                }))
        };
        let line = h_flex().h(gpui::rems(ROW)).w_full().px_2().gap_2();
        let i = match row {
            Row::Names => {
                let left = self.listed.left.len();
                return line
                    .font_semibold()
                    .child(div().flex_1().child("File names"))
                    .when(left > 0, |d| {
                        let all = self.name_matches + left;
                        d.child(
                            div()
                                .debug_selector(|| "all-names".into())
                                .font_weight(gpui::FontWeight::NORMAL)
                                .child(
                                    Button::new("all-names")
                                        .ghost()
                                        .xsmall()
                                        .label(format!("Show all {all}"))
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.list_all_names(cx)),
                                        ),
                                ),
                        )
                    })
                    .child(div().text_color(muted).child(self.name_matches.to_string()))
                    .into_any_element();
            }
            Row::File(first, count) => {
                return line
                    .font_semibold()
                    .child(file(&self.choices[first].path, Vec::new()))
                    .child(div().text_color(muted).child(count.to_string()))
                    .into_any_element();
            }
            Row::Choice(i) => i,
        };
        let to = &self.choices[i];
        let row = line
            .id(("choice", i))
            .debug_selector(move || format!("choice-{i}"))
            .when(i == self.chosen, |d| d.bg(active))
            .cursor_pointer()
            .hover(|d| d.bg(active))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_choice(i, window, cx);
                cx.notify();
            }));
        if i < self.name_matches {
            let (name, _) = parts(&to.path);
            let row = row.pl_4().child(file(&to.path, self.name_fills(&name)));
            return row.into_any_element();
        }
        let label = self.previews.get(i).cloned().unwrap_or_default();
        let name_at = self.listed.names_at.get(i).copied();
        let mut fills = match self.outlining {
            true => Vec::new(),
            false => self.picker_fills(&label),
        };
        // Of a declaration, only its name is what was looked for.
        fills.retain(|r| r.start >= name_at.unwrap_or(0));
        let kind = name_at.map(|at| {
            let style = HighlightStyle {
                color: Some(muted),
                ..Default::default()
            };
            (0..at.min(label.len()), style)
        });
        // A problem's severity is colored as its underline.
        let severity = self.listed.severities.get(i).map(|&severity| {
            let style = HighlightStyle {
                color: Some(crate::lsp::severity_color(severity, cx)),
                ..Default::default()
            };
            (0..crate::lsp::severity_name(severity).len(), style)
        });
        let styles = kind
            .into_iter()
            .chain(severity)
            .chain(fills.into_iter().map(|r| (r, fill)))
            .collect::<Vec<_>>();
        let plain = self.symboling || !self.actions.is_empty();
        row.when(!plain, |d| {
            // Wide enough for the longest number, so they line up.
            d.pl_4().child(
                div()
                    .flex_none()
                    .min_w(gpui::rems(0.65 * self.listed.digits as f32))
                    .text_right()
                    .text_color(muted)
                    .font_family(theme.mono_font_family.clone())
                    .child(self.number_of(i)),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(theme.mono_font_family.clone())
                .child(StyledText::new(label).with_highlights(styles)),
        )
        .when(self.symboling, |d| {
            d.child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .max_w(gpui::relative(0.6))
                    .truncate_path()
                    .child(format!("{}:{}", to.path.display(), to.line + 1)),
            )
        })
        .into_any_element()
    }

    /// The line of choice `i`, with its column when another is in that line.
    fn number_of(&self, i: usize) -> String {
        let at = |i: usize| self.choices.get(i).map(|c| (&c.path, c.line));
        let to = &self.choices[i];
        match (i > self.name_matches && at(i - 1) == at(i)) || at(i + 1) == at(i) {
            true => format!("{}:{}", to.line + 1, to.column + 1),
            false => (to.line + 1).to_string(),
        }
    }

    /// The lines the preview shows for line `line`: a third of them before it.
    fn preview_of(&self, line: usize) -> excerpt::Around {
        let count = self.preview_lines();
        excerpt::Around {
            line,
            before: count / 3,
            count,
        }
    }

    /// The list with its box and preview, over the top of the editor, so the text does not move when
    /// it opens or closes. Code actions are listed by the cursor's line, with no preview.
    pub(super) fn picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let acting = !self.finding && !self.actions.is_empty();
        let theme = cx.theme();
        let (border, muted, ground) = (theme.border, theme.muted_foreground, theme.popover);
        let mono = theme.mono_font_family.clone();
        let preview = self.choice_text().map(|(to, text)| {
            let fills = |line: &str| match self.outlining || self.chosen < self.name_matches {
                true => Vec::new(),
                false => self.picker_fills(line),
            };
            excerpt::draw(
                (&to.path, text),
                self.preview_of(to.line),
                &self.listed.colors,
                fills,
                cx,
            )
        });
        let preview = v_flex()
            .id("picker-preview")
            .debug_selector(|| "picker-preview".into())
            .w(gpui::relative(0.5))
            .flex_none()
            .overflow_hidden()
            .border_l_1()
            .border_color(border)
            .text_sm()
            .font_family(mono)
            .children(preview.into_iter().flatten());
        let nothing = self.finding && self.choices.is_empty() && self.searching.is_none();
        let nothing = nothing.then(|| {
            let typed = !self.find_box.read(cx).value().trim().is_empty();
            let everywhere = !self.finds_in_files() || self.within(cx).is_everything();
            let says = match (typed, self.outlining) {
                _ if self.find_error.is_some() => self.find_error.clone().unwrap_or_default(),
                (true, _) if !everywhere => "no matches in these files".into(),
                (true, _) => "no matches".into(),
                (false, true) => "no declarations found".into(),
                (false, false) => "type to search".into(),
            };
            div().px_2().py_1().text_color(muted).child(says)
        });
        let hint = if self.is_replacing() {
            "tab to the other boxes, enter there to preview, esc to close"
        } else if self.finding {
            "type to search, up and down to choose, enter to open, esc to close"
        } else if acting {
            "enter to apply, esc to close"
        } else {
            "click to open, enter to open and close, esc to close"
        };
        let header = h_flex()
            .gap_2()
            .px_2()
            .py_1()
            .text_xs()
            .text_color(muted)
            .child(self.choices_title.clone())
            .when(self.finding && self.searching.is_some(), |d| {
                d.child(Spinner::new().xsmall().color(muted))
            })
            .child(div().flex_1())
            .child(div().min_w_0().truncate().child(hint))
            .child(
                Button::new("picker-close")
                    .ghost()
                    .xsmall()
                    .label("Close")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.cancel_pick(window, cx);
                        cx.notify();
                    })),
            );
        let list = uniform_list(
            "picker-rows",
            self.listed.rows.len(),
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let rows = this.listed.rows.get(range).unwrap_or_default();
                rows.iter()
                    .map(|row| this.choice_row(*row, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .with_sizing_behavior(ListSizingBehavior::Infer)
        .track_scroll(&self.listed.scroll)
        .debug_selector(|| "picker-list".into())
        .flex_1()
        .min_w_0();
        let editor = self.editor.read(cx);
        let (cursor, viewport) = (editor.cursor(), editor.input_bounds());
        let (corner, y, room) = self.beside_line(cursor, cx);
        let panel = v_flex()
            .id("picker")
            .debug_selector(|| "picker".into())
            .key_context(crate::PICKER_CONTEXT)
            .track_focus(&self.picker)
            .occlude()
            .map(|d| match acting {
                true => d
                    .w(px(420.).min(viewport.size.width))
                    .max_h(room.clamp(px(80.), px(320.)))
                    .rounded_md()
                    .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                        this.cancel_pick(window, cx);
                        cx.notify();
                    })),
                false => d
                    .absolute()
                    .top_0()
                    .left(px(8.))
                    .right(px(8.))
                    .max_h(gpui::relative(super::place::PICKER))
                    .rounded_b_md(),
            })
            .overflow_hidden()
            .bg(ground)
            .border_1()
            .when(!acting, |d| d.border_t_0())
            .shadow_lg()
            .border_color(border)
            .child(header)
            .when(self.finding, |d| {
                let find = Input::new(&self.find_box).small().cleanable(true);
                d.child(
                    h_flex()
                        .gap_2()
                        .px_2()
                        .pb_1()
                        .child(div().flex_1().child(find))
                        .when(self.finds_in_files(), |d| {
                            let change =
                                |this: &mut Self,
                                 part: Part,
                                 window: &mut Window,
                                 cx: &mut Context<Self>| {
                                    this.match_as(|matching| *part(matching) ^= true, window, cx);
                                };
                            let context = crate::PICKER_CONTEXT;
                            d.child(matching_part(self.matching, context, change, cx))
                        })
                        // Replacing, it is after the box that tab goes to.
                        .when(self.finds_in_files() && !self.replacing, |d| {
                            d.child(self.within_part(muted))
                        }),
                )
            })
            .when(self.is_replacing(), |d| d.child(self.replace_row(cx)))
            .on_action(cx.listener(|this, _: &crate::MatchCase, window, cx| {
                this.match_as(|matching| matching.case ^= true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::MatchWholeWord, window, cx| {
                this.match_as(|matching| matching.word ^= true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::MatchExpression, window, cx| {
                this.match_as(|matching| matching.regex ^= true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.move_choice(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_choice(1, cx)))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| {
                match this.finding {
                    _ if this.enter_previews(window, cx) => this.preview_replace(window, cx),
                    true => this.find_pick(window, cx),
                    false => this.pick(this.chosen, window, cx),
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                this.cancel_pick(window, cx);
                cx.notify();
            }))
            .children(nothing)
            .when(!self.choices.is_empty(), |d| {
                d.child(
                    h_flex()
                        .flex_1()
                        .min_h_0()
                        .items_stretch()
                        .child(list)
                        .when(!acting, |d| d.child(preview)),
                )
            });
        if !acting {
            return panel.into_any_element();
        }
        let left = (self.editor.read(cx).range_to_bounds(&(cursor..cursor)))
            .map_or(viewport.left(), |cursor| cursor.left());
        gpui::deferred(
            gpui::anchored()
                .anchor(corner)
                .position(gpui::point(left, y))
                .snap_to_window()
                .child(panel),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_line_shows_around_its_match() {
        assert_eq!(brief("\t  a b \n", 3, 60), "a b");
        let line = format!("  {}needle{}", "x".repeat(1000), "y".repeat(1000));
        let shown = brief(&line, 1002, 60);
        assert!(
            shown.starts_with("...x") && shown.contains("xneedley"),
            "{shown}"
        );
        assert_eq!(shown.chars().count(), LINE + 3);
        // Near the start, it shows from there.
        let shown = brief(&format!("needle{line}"), 0, 60);
        assert!(shown.starts_with("needle"), "{shown}");
        // One of a common length too, when a row would cut it before the match.
        let line = "    result, err := pull_requests(client, opts.detector, base, filters)";
        let at = |text: &str| line.find(text).unwrap();
        assert_eq!(brief(line, at("client"), 60), line.trim());
        let shown = "...opts.detector, base, filters)";
        assert_eq!(brief(line, at("base"), 60), shown);
        // Less fits a narrow row.
        let shown = "..._requests(client, opts.detector, base, filters)";
        assert_eq!(brief(line, at("client"), 32), shown);
    }

    #[test]
    fn a_file_is_its_name_and_its_directory() {
        let of = |path: &str| parts(Path::new(path));
        assert_eq!(of("a/b/c.rs"), ("c.rs".into(), Some("a/b".into())));
        assert_eq!(of("c.rs"), ("c.rs".into(), None));
    }
}
