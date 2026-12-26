//! Find in a diff (WORKSP-8): a bar above the rows takes the text, every match in the shown
//! file's rows is filled, and enter, F3, or `n` in vim mode go to the next. With "All files",
//! the other files are searched off the UI thread, and stepping goes on into them.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::component::Selectable;

use super::*;

/// What a [`DiffView`] keeps for finding text in its rows.
pub struct FindState {
    /// The box the text is typed in.
    pub(super) input: Entity<InputState>,
    /// Whether the bar shows.
    pub open: bool,
    /// The matches in the shown file: each row with one, and the bytes of the row's line.
    pub found: Vec<(usize, Range<usize>)>,
    /// The text `found` has the matches of.
    pub(super) found_of: String,
    /// The index in `found` of the match last gone to.
    pub at: Option<usize>,
    /// Whether all the diff's files are searched.
    pub all: bool,
    /// With `all`, how many matches each file with any has.
    counts: HashMap<PathBuf, usize>,
    /// What `counts` are of.
    searched: Option<Searched>,
    /// Set to stop the search being run; `None` when none is.
    searching: Option<Arc<AtomicBool>>,
    /// The file being shown to go into, and whether to its first match (1) or its last (-1).
    then: Option<(usize, isize)>,
}

/// What a search of all files looked for, and where.
#[derive(PartialEq)]
struct Searched {
    query: String,
    base: String,
    rev: Option<String>,
    ignore_whitespace: bool,
    files: Vec<Changed>,
}

impl FindState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<DiffView>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
        cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::Change => {
                    this.find_matches(cx);
                    // As one types, the first match from the cursor on.
                    this.find_step(0, window, cx);
                }
                // Vim's enter takes the match shown, which `n` goes on from.
                InputEvent::PressEnter { .. } if crate::settings::settings(cx).vim => {
                    window.focus(&this.focus, cx);
                    cx.notify();
                }
                // shift-enter is bound to the previous.
                InputEvent::PressEnter { .. } => this.find_step(1, window, cx),
                _ => {}
            }
        })
        .detach();
        FindState {
            input,
            open: false,
            found: Vec::new(),
            found_of: String::new(),
            at: None,
            all: false,
            counts: HashMap::new(),
            searched: None,
            searching: None,
            then: None,
        }
    }
}

/// The byte ranges of `line` holding `query`, apart: ignoring case unless `query` has an
/// uppercase letter.
pub fn find_in(line: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let exact = |line: &str| {
        line.match_indices(query)
            .map(|(i, m)| i..i + m.len())
            .collect()
    };
    if query.chars().any(char::is_uppercase) {
        return exact(line);
    }
    let (hay, needle) = (line.to_lowercase(), query.to_lowercase());
    // Lowercasing can change lengths; then the bytes would not line up.
    if hay.len() != line.len() || needle.len() != query.len() {
        return exact(line);
    }
    hay.match_indices(&needle)
        .map(|(i, m)| i..i + m.len())
        .filter(|r| line.is_char_boundary(r.start) && line.is_char_boundary(r.end))
        .collect()
}

impl DiffView {
    /// Shows the find bar with its text selected, to type over it.
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = true;
        self.find.input.update(cx, |input, cx| {
            input.select_all(window, cx);
            input.focus(window, cx);
        });
        self.find_matches(cx);
        cx.notify();
    }

    /// Hides the find bar and its fills, giving the rows the keys; F3 and `n` still go to the
    /// text it had.
    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The text the find bar has.
    pub fn find_query(&self, cx: &App) -> String {
        self.find.input.read(cx).value().to_string()
    }

    /// Finds the bar's text in the shown file's rows again.
    pub(super) fn find_matches(&mut self, cx: &mut Context<Self>) {
        self.find_here(self.find_query(cx));
        self.find.at = None;
        if self.find.all {
            self.search_all(cx);
        }
    }

    /// Finds `query` in the shown file's rows.
    pub(super) fn find_here(&mut self, query: String) {
        self.find.found = (self.diff.spans.iter().enumerate())
            .flat_map(|(row, span)| {
                let line = &self.diff.text[span.clone()];
                find_in(line, &query).into_iter().map(move |r| (row, r))
            })
            .collect();
        self.find.found_of = query;
    }

    /// Searches all the files, or only the shown one.
    pub fn set_find_all(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.find.all = all;
        self.find_matches(cx);
        self.find_step(0, window, cx);
        cx.notify();
    }

    /// Counts the matches in every file off the UI thread, unless they are counted or being
    /// counted for this text and these files. Binary files, and generated and large ones not
    /// shown on request, are left out. A search for other text stops the one running.
    fn search_all(&mut self, cx: &mut Context<Self>) {
        let searched = Searched {
            query: self.find_query(cx),
            base: self.base.clone(),
            rev: self.rev.clone(),
            ignore_whitespace: self.ignore_whitespace,
            files: self.files.clone(),
        };
        if self.find.searched.as_ref() == Some(&searched) {
            return;
        }
        if let Some(running) = self.find.searching.take() {
            running.store(true, Ordering::Relaxed);
        }
        self.find.counts.clear();
        let query = searched.query.clone();
        self.find.searched = Some(searched);
        if query.is_empty() {
            return;
        }
        let files: Vec<_> = (self.files.iter())
            .filter(|file| !self.folds_unseen(file))
            .map(|file| (file.path.clone(), file.from.clone(), self.compute_for(file)))
            .collect();
        let (repo, base, rev) = (self.repo.clone(), self.base.clone(), self.rev.clone());
        let stop = Arc::new(AtomicBool::new(false));
        self.find.searching = Some(stop.clone());
        let stopped = stop.clone();
        let counting = cx.background_spawn(async move {
            let mut counts = HashMap::new();
            for (path, from, how) in files {
                if stopped.load(Ordering::Relaxed) {
                    break;
                }
                let diff = compute(&repo, &path, from.as_deref(), &base, rev.as_deref(), how);
                let Ok(Some(diff)) = diff else {
                    continue;
                };
                let lines = diff.spans.iter().map(|span| &diff.text[span.clone()]);
                let count: usize = lines.map(|line| find_in(line, &query).len()).sum();
                if count > 0 {
                    counts.insert(path, count);
                }
            }
            counts
        });
        cx.spawn(async move |this, cx| {
            let counts = counting.await;
            let _ = this.update(cx, |this, cx| {
                let current = this.find.searching.as_ref();
                if current.is_some_and(|c| Arc::ptr_eq(c, &stop)) {
                    this.find.searching = None;
                    this.find.counts = counts;
                    this.status = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// How many matches file `index` has: the shown one's as its rows have them.
    fn matches_in(&self, index: usize) -> usize {
        if index == self.selected {
            return self.find.found.len();
        }
        let path = self.files.get(index).map(|f| &f.path);
        path.and_then(|p| self.find.counts.get(p))
            .copied()
            .unwrap_or(0)
    }

    /// The next file after the shown one (`by` 1) or before it (-1), around the list, with a
    /// match.
    fn file_with_match(&self, by: isize) -> Option<usize> {
        let count = self.files.len();
        let step = if by < 0 { count.saturating_sub(1) } else { 1 };
        (1..count)
            .map(|n| (self.selected + n * step) % count)
            .find(|&i| self.matches_in(i) > 0)
    }

    /// Goes to the match after the cursor's place (`by` 1), before it (-1), or at or after it
    /// (0), wrapping at the file's ends, or with all files searched going on into the next or
    /// previous file with a match; says when there is none.
    pub fn find_step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.find_query(cx).is_empty() {
            self.status = Some("nothing to find".into());
            cx.notify();
            return;
        }
        let here = (self.cursor, self.caret.unwrap_or(0));
        let at = |&(row, ref r): &(usize, Range<usize>)| (row, r.start);
        let found = &self.find.found;
        let ahead = match by {
            ..0 => found.iter().rposition(|m| at(m) < here),
            0 => found.iter().position(|m| at(m) >= here),
            _ => found.iter().position(|m| at(m) > here),
        };
        // Past the file's last match that way: on into another file.
        if ahead.is_none() && by != 0 && self.find.all {
            if self.find.searching.is_some() {
                self.status = Some("still searching the other files".into());
                cx.notify();
                return;
            }
            // One being shown already takes the step.
            if self.find.then.is_some() && self.loading.is_some() {
                return;
            }
            if let Some(index) = self.file_with_match(by) {
                self.find.then = Some((index, by));
                self.select_later(index, false, window, cx);
                return;
            }
        }
        let count = self.find.found.len();
        if count == 0 {
            self.find.at = None;
            let within = match self.find.all {
                true => "any file",
                false => "this file",
            };
            self.status = Some(format!("\"{}\" is not in {within}", self.find_query(cx)));
            cx.notify();
            return;
        }
        let wrapped = if by < 0 { count - 1 } else { 0 };
        self.go_to_match(ahead.unwrap_or(wrapped), window, cx);
    }

    /// Has the find bar look for `text`, and goes to the match after the cursor's place (`by` 1)
    /// or before it (-1), the rows keeping the keys.
    pub(super) fn find_text(
        &mut self,
        text: &str,
        by: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.find.open = true;
        (self.find.input).update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        self.find_matches(cx);
        self.find_step(by, window, cx);
    }

    /// Takes the step into the file now shown, when one was waiting for it.
    pub(super) fn find_arrived(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let waiting = self.find.then.take();
        let count = self.find.found.len();
        if let Some((_, by)) = waiting.filter(|&(index, _)| index == self.selected && count > 0) {
            let i = if by < 0 { count - 1 } else { 0 };
            self.go_to_match(i, window, cx);
        }
    }

    /// Goes to match `i` of the shown file.
    fn go_to_match(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (row, range) = self.find.found[i].clone();
        self.jump_to(row..row + 1, window, cx);
        self.caret = Some(range.start);
        self.find.at = Some(i);
        self.status = None;
        cx.notify();
    }

    /// The matches in row `row`, as shown, and whether each is the one last gone to.
    pub(super) fn found_in_row(&self, row: usize) -> Vec<(Range<usize>, bool)> {
        if !self.find.open {
            return Vec::new();
        }
        let line = &self.diff.text[self.diff.spans[row].clone()];
        let start = self.find.found.partition_point(|(r, _)| *r < row);
        (self.find.found[start..].iter().enumerate())
            .take_while(|(_, (r, _))| *r == row)
            .map(|(i, (_, range))| {
                let shown =
                    self.shown_offset(line, range.start)..self.shown_offset(line, range.end);
                (shown, self.find.at == Some(start + i))
            })
            .collect()
    }

    /// Where the match gone to is among the matches, and how many there are.
    pub fn find_place(&self, cx: &App) -> String {
        if self.find_query(cx).is_empty() {
            return String::new();
        }
        let (before, total, files) = match self.find.all {
            true => {
                let counts: Vec<_> = (0..self.files.len()).map(|i| self.matches_in(i)).collect();
                let before = counts.iter().take(self.selected).sum();
                let files = counts.iter().filter(|&&n| n > 0).count();
                (before, counts.iter().sum(), Some(files))
            }
            false => (0, self.find.found.len(), None),
        };
        if self.find.all && self.find.searching.is_some() {
            return "searching...".into();
        }
        let among = match files {
            Some(1) => " in 1 file".to_owned(),
            Some(files) => format!(" in {files} files"),
            None => String::new(),
        };
        match (self.find.at, total) {
            (_, 0) => "no matches".into(),
            (Some(i), total) => format!("{} of {total}{among}", before + i + 1),
            (None, 1) => format!("1 match{among}"),
            (None, total) => format!("{total} matches{among}"),
        }
    }

    /// The find bar: the box, the place among the matches, and buttons to step and close.
    pub(super) fn find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.find.open {
            return None;
        }
        let more = (self.files.len() > 1).then(|| {
            let all = self.find.all;
            Button::new("find-all-files")
                .debug_selector(|| "find-all-files".into())
                .ghost()
                .xsmall()
                .label("All files")
                .selected(all)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_find_all(!all, window, cx);
                }))
                .into_any_element()
        });
        let view = cx.entity().downgrade();
        let close = view.clone();
        let bar = find_bar(
            &self.find.input,
            self.find_place(cx),
            crate::DIFF_CONTEXT,
            move |by, window, cx| {
                let _ = view.update(cx, |view, cx| view.find_step(by, window, cx));
            },
            move |window, cx| {
                let _ = close.update(cx, |view, cx| view.close_find(window, cx));
            },
            more,
            cx,
        );
        Some(bar.debug_selector(|| "diff-find".into()).into_any_element())
    }
}

/// What a match is filled with, as the code view's search fills them: the one gone to
/// (`current`) in the selection's color.
pub(crate) fn found_fill(current: bool, theme: &gpui::component::Theme) -> gpui::Hsla {
    match current {
        true => theme.selection,
        false => gpui::Hsla {
            s: 0.1,
            ..theme.selection
        },
    }
}

/// A find bar: the box, `place`, where the match gone to is, buttons to `step` and `close`,
/// whose keys are `context`'s, and what `more` the view has.
pub(crate) fn find_bar(
    input: &Entity<InputState>,
    place: String,
    context: &'static str,
    step: impl Fn(isize, &mut Window, &mut App) + Clone + 'static,
    close: impl Fn(&mut Window, &mut App) + Clone + 'static,
    more: Option<AnyElement>,
    cx: &App,
) -> gpui::Div {
    let theme = cx.theme();
    let (border, muted) = (theme.border, theme.muted_foreground);
    let context = Some(context);
    let (back, cancel) = (step.clone(), close.clone());
    h_flex()
        .key_context(FIND_CONTEXT)
        .h(px(32.))
        .gap_1()
        .px_2()
        .border_b_1()
        .border_color(border)
        .child(
            div()
                .w(px(280.))
                .child(Input::new(input).small().cleanable(true)),
        )
        .child(div().px_1().text_xs().text_color(muted).child(place))
        .child(
            Button::new("find-previous")
                .ghost()
                .xsmall()
                .icon(IconName::ChevronUp)
                .tooltip_with_action("Previous match", &crate::FindPrevious, context)
                .on_click(move |_, window, cx| back(-1, window, cx)),
        )
        .child(
            Button::new("find-next")
                .ghost()
                .xsmall()
                .icon(IconName::ChevronDown)
                .tooltip_with_action("Next match", &crate::FindNext, context)
                .on_click(move |_, window, cx| step(1, window, cx)),
        )
        .children(more)
        .child(div().flex_1())
        .child(
            Button::new("find-close")
                .ghost()
                .xsmall()
                .icon(IconName::X)
                .tooltip("Close")
                .on_click(move |_, window, cx| close(window, cx)),
        )
        .on_action(move |_: &crate::Cancel, window, cx| cancel(window, cx))
}

/// Key context of a find bar.
pub const FIND_CONTEXT: &str = "DiffFind";

#[cfg(test)]
mod tests {
    use super::find_in;

    #[test]
    fn find_ignores_case_until_an_uppercase_letter() {
        assert_eq!(find_in("Foo foo FOO", "foo"), vec![0..3, 4..7, 8..11]);
        assert_eq!(find_in("Foo foo FOO", "Foo"), vec![0..3]);
        assert_eq!(find_in("aaaa", "aa"), vec![0..2, 2..4]);
        assert_eq!(find_in("x", ""), Vec::<std::ops::Range<usize>>::new());
        // Lowercasing the line changes its length: found as typed.
        assert_eq!(find_in("İx ix", "ix"), vec![4..6]);
    }
}
