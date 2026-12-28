//! Find in a diff (WORKSP-8): a bar above the rows takes the text, every match in the shown
//! file's rows is filled, and enter, F3, or `n` in vim mode go to the next. With "All files",
//! the other files are searched off the UI thread, and stepping goes on into them.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use detente_core::matching::Matching;
use gpui::component::Selectable;

use super::*;
use crate::find_bar::{FIND_CONTEXT, Part, Sought, find_bar, matching_keys, matching_part};

/// What a [`DiffView`] keeps for finding text in its rows.
pub struct FindState {
    /// The box the text is typed in.
    pub(super) input: Entity<InputState>,
    /// Whether the bar shows.
    pub open: bool,
    /// The matches in the shown file: each row with one, and the bytes of the row's line.
    pub found: Vec<(usize, Range<usize>)>,
    /// What `found` has the matches of.
    pub(super) sought: Sought,
    pub matching: Matching,
    /// Whether `matching` is for the word that `*` took, not for what is typed next.
    for_word: bool,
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
    /// The lines of the files searched, for the next search of the same revision.
    texts: Texts,
    /// The file being shown to go into, and whether to its first match (1) or its last (-1).
    then: Option<(usize, isize)>,
}

/// The text of each file's diff, and where its lines are in it.
type Texts = Arc<Mutex<HashMap<PathBuf, Arc<(String, Vec<Range<usize>>)>>>>;

/// How long a search waits for more to be typed when it takes another's place.
const TYPING: Duration = Duration::from_millis(200);

/// What a search of all files looked for, and where.
#[derive(PartialEq)]
struct Searched {
    sought: Sought,
    base: String,
    rev: Option<String>,
    ignore_whitespace: bool,
    files: Vec<Changed>,
}

impl Searched {
    /// Whether `other` looks in the same texts.
    fn same_texts(&self, other: &Searched) -> bool {
        self.base == other.base
            && self.rev == other.rev
            && self.ignore_whitespace == other.ignore_whitespace
            && self.files == other.files
    }
}

impl FindState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<DiffView>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
        cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::Change => {
                    if std::mem::take(&mut this.find.for_word) {
                        this.find.matching = Matching::default();
                    }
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
            sought: Sought::default(),
            matching: Matching::default(),
            for_word: false,
            at: None,
            all: false,
            counts: HashMap::new(),
            searched: None,
            searching: None,
            texts: Texts::default(),
            then: None,
        }
    }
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
        self.find_here(Sought::new(&self.find_query(cx), self.find.matching));
        self.find.at = None;
        if self.find.all {
            self.search_all(cx);
        }
    }

    /// Finds `sought` in the shown file's rows.
    pub(super) fn find_here(&mut self, sought: Sought) {
        self.find.found = (self.diff.spans.iter().enumerate())
            .flat_map(|(row, span)| {
                let found = sought.places(&self.diff.text[span.clone()]);
                found.into_iter().map(move |r| (row, r))
            })
            .collect();
        self.find.sought = sought;
    }

    /// Turns a part of what counts as a match on or off, and finds again.
    pub(super) fn find_as(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        *part(&mut self.find.matching) ^= true;
        self.find.for_word = false;
        self.find_matches(cx);
        self.find_step(0, window, cx);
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
            sought: self.find.sought.clone(),
            base: self.base.clone(),
            rev: self.rev.clone(),
            ignore_whitespace: self.ignore_whitespace,
            files: self.files.clone(),
        };
        if self.find.searched.as_ref() == Some(&searched) {
            return;
        }
        let mut after = Duration::ZERO;
        if let Some(running) = self.find.searching.take() {
            running.store(true, Ordering::Relaxed);
            after = TYPING;
        }
        // Those of the work tree can be others by now.
        let same = (self.find.searched.as_ref()).is_some_and(|was| was.same_texts(&searched));
        if !same || self.rev.is_none() {
            self.find.texts = Texts::default();
        }
        let texts = self.find.texts.clone();
        self.find.counts.clear();
        let sought = searched.sought.clone();
        self.find.searched = Some(searched);
        if sought.matcher().is_none() {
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
        let waiting = cx.background_executor().timer(after);
        let counting = cx.background_spawn(async move {
            let mut counts = HashMap::new();
            if !after.is_zero() {
                waiting.await;
            }
            for (path, from, how) in files {
                if stopped.load(Ordering::Relaxed) {
                    break;
                }
                let known = texts
                    .lock()
                    .ok()
                    .and_then(|texts| texts.get(&path).cloned());
                let read = known.or_else(|| {
                    let (from, rev) = (from.as_deref(), rev.as_deref());
                    let diff = compute(&repo, &path, from, &base, rev, how).ok()??;
                    let read = Arc::new((diff.text, diff.spans));
                    if let Ok(mut texts) = texts.lock() {
                        texts.insert(path.clone(), read.clone());
                    }
                    Some(read)
                });
                let Some(read) = read else {
                    continue;
                };
                let (text, spans) = &*read;
                let lines = spans.iter().map(|span| &text[span.clone()]);
                let count: usize = lines.map(|line| sought.places(line).len()).sum();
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
        if self.find.sought.matcher().is_none() {
            self.status = Some(self.find.sought.not_found(""));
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
            self.status = Some(self.find.sought.not_found(within));
            cx.notify();
            return;
        }
        let wrapped = if by < 0 { count - 1 } else { 0 };
        self.go_to_match(ahead.unwrap_or(wrapped), window, cx);
    }

    /// Has the find bar look for the word `text` as it is written, and goes to the match after the
    /// cursor's place (`by` 1) or before it (-1), the rows keeping the keys.
    pub(super) fn find_word_of(
        &mut self,
        text: &str,
        by: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.find.open = true;
        (self.find.input).update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        self.find.matching = Matching {
            case: true,
            word: true,
            regex: false,
        };
        self.find.for_word = true;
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
    pub fn find_place(&self) -> String {
        let sought = &self.find.sought;
        if !self.find.all || sought.matcher().is_none() {
            return sought.place(self.find.at, self.find.found.len());
        }
        if self.find.searching.is_some() {
            return "searching...".into();
        }
        let counts: Vec<_> = (0..self.files.len()).map(|i| self.matches_in(i)).collect();
        let before: usize = counts.iter().take(self.selected).sum();
        let place = sought.place(self.find.at.map(|i| before + i), counts.iter().sum());
        match counts.iter().filter(|&&n| n > 0).count() {
            0 => place,
            1 => format!("{place} in 1 file"),
            files => format!("{place} in {files} files"),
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
        });
        let matching = matching_part(self.find.matching, FIND_CONTEXT, Self::find_as, cx);
        let more = h_flex().gap_1().child(matching).children(more);
        let view = cx.entity().downgrade();
        let close = view.clone();
        let bar = find_bar(
            &self.find.input,
            self.find_place(),
            crate::DIFF_CONTEXT,
            move |by, window, cx| {
                let _ = view.update(cx, |view, cx| view.find_step(by, window, cx));
            },
            move |window, cx| {
                let _ = close.update(cx, |view, cx| view.close_find(window, cx));
            },
            more.into_any_element(),
            cx,
        );
        let bar = matching_keys(bar, Self::find_as, cx);
        Some(bar.debug_selector(|| "diff-find".into()).into_any_element())
    }
}
