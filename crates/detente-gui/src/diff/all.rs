//! Every file of a diff in one scroll (WORKSP-8): each under a header, the one at the top kept
//! there. The view's own fields are of the shown file, the one the cursor is in; the others'
//! are kept here, put in place of them while a row of theirs is drawn. A file's diff is
//! computed as it comes near the view, with a placeholder of about its height until then.

use super::*;
use crate::chrome::path_text;
use crate::find_bar::Sought;

/// The other files' diffs kept; past it, those furthest from the view are dropped.
const KEPT: usize = 100;

/// The height of a file's header.
const HEADER: f32 = 28.;

/// The list items of a file not computed: its header and a placeholder.
const UNLOADED: usize = 2;

/// What a [`DiffView`] showing all its files keeps beside the shown file's fields.
pub(super) struct AllFiles {
    /// The files in the list, in order: their index in `files` and their path.
    order: Vec<(usize, PathBuf)>,
    /// The list item each of `order` starts at, its header, and after them the count of items.
    starts: Vec<usize>,
    /// The files computed, but the shown one.
    kept: HashMap<PathBuf, FileState>,
    /// The files being computed.
    asked: HashSet<PathBuf>,
    /// The revisions compared, and whether whitespace is ignored, that `kept` is of.
    of: Compared,
    /// Whether what is listed under rows may have changed, so the kept files are listed again.
    stale: bool,
    /// The path of the shown file.
    shown: PathBuf,
    /// Whether the view was last moved with the wheel: the shown file is then the top one.
    following: bool,
}

type Compared = (String, Option<String>, bool);

/// The fields of a [`DiffView`] that are of one file.
struct FileState {
    /// How many list items it takes ([`DiffView::length`]).
    length: usize,
    /// The file as listed when its diff was computed.
    changed: Option<Changed>,
    /// Whether the file changed since.
    old: bool,
    /// Whether it was computed to show even if it folds.
    on_request: bool,
    stamp: Stamp,
    loaded: bool,
    diff: Diff,
    words: Vec<Vec<Range<usize>>>,
    error: Option<String>,
    skipped: bool,
    highlighter: SyntaxHighlighter,
    kind: crate::chrome::FileKind,
    declarations: InDiff,
    unfolded: Vec<Range<usize>>,
    items: Vec<Item>,
    item_of_row: Vec<usize>,
    file_items: usize,
    thread_rows: Vec<(usize, usize)>,
    cursor: usize,
    problems: Vec<RowProblem>,
    read_rows: Vec<Range<usize>>,
    moved: super::moved::MovedRows,
    found: Vec<(usize, Range<usize>)>,
    sought: Sought,
}

impl FileState {
    /// A file whose diff is not computed.
    fn new() -> Self {
        FileState {
            length: UNLOADED,
            changed: None,
            old: false,
            on_request: false,
            stamp: None,
            loaded: false,
            diff: Diff::default(),
            words: Vec::new(),
            error: None,
            skipped: false,
            highlighter: SyntaxHighlighter::new("text"),
            kind: Default::default(),
            declarations: InDiff::default(),
            unfolded: Vec::new(),
            items: Vec::new(),
            item_of_row: Vec::new(),
            file_items: 0,
            thread_rows: Vec::new(),
            cursor: 0,
            problems: Vec::new(),
            read_rows: Vec::new(),
            moved: Default::default(),
            found: Vec::new(),
            sought: Sought::default(),
        }
    }

    /// Puts the file's fields in `view`, and the view's here.
    fn swap(&mut self, view: &mut DiffView) {
        use std::mem::swap;
        swap(&mut self.stamp, &mut view.shown_stamp);
        swap(&mut self.loaded, &mut view.loaded);
        swap(&mut self.diff, &mut view.diff);
        swap(&mut self.words, &mut view.words);
        swap(&mut self.error, &mut view.error);
        swap(&mut self.skipped, &mut view.skipped);
        swap(&mut self.highlighter, &mut view.highlighter);
        swap(&mut self.kind, &mut view.kind);
        swap(&mut self.declarations, &mut view.declarations);
        swap(&mut self.unfolded, &mut view.unfolded);
        swap(&mut self.items, &mut view.items);
        swap(&mut self.item_of_row, &mut view.item_of_row);
        swap(&mut self.file_items, &mut view.file_items);
        swap(&mut self.thread_rows, &mut view.pr.thread_rows);
        swap(&mut self.cursor, &mut view.cursor);
        swap(&mut self.problems, &mut view.problems);
        swap(&mut self.read_rows, &mut view.read_rows);
        swap(&mut self.moved, &mut view.moved);
        swap(&mut self.found, &mut view.find.found);
        swap(&mut self.sought, &mut view.find.sought);
    }
}

/// What a file shows in place of rows.
enum Card {
    Loading,
    Says(String),
    /// Folded until asked for.
    Folded(&'static str),
    Image,
}

impl AllFiles {
    /// The place in `order` of file `index`.
    fn place(&self, index: usize) -> Option<usize> {
        self.order.binary_search_by_key(&index, |(i, _)| *i).ok()
    }

    /// The place in `order` of the file list item `item` is of, and the item's place in it: 0
    /// for its header.
    fn at(&self, item: usize) -> Option<(usize, usize)> {
        let place = self.starts.partition_point(|&start| start <= item);
        let place = place.checked_sub(1).filter(|&p| p < self.order.len())?;
        Some((place, item - self.starts[place]))
    }
}

impl DiffView {
    /// Whether every file shows in one scroll.
    pub fn all_files(&self) -> bool {
        self.all.is_some()
    }

    /// With every file in one scroll, how many files' diffs are kept beside the shown one's.
    pub fn files_kept(&self) -> usize {
        self.all.as_ref().map_or(0, |all| all.kept.len())
    }

    /// Shows every file in one scroll, or only the shown one again, keeping the cursor's place.
    pub fn toggle_all_files(&mut self, cx: &mut Context<Self>) {
        self.told.clear();
        match self.all.take() {
            None => {
                self.all = Some(self.no_others());
                self.sync_all(cx);
                self.find.all = true;
            }
            Some(_) => {
                self.lines.reset(self.items.len());
                self.find.all = false;
                self.load_images(cx);
            }
        }
        self.find_matches(cx);
        self.scroll_to_header();
        self.reveal(self.cursor);
        cx.notify();
    }

    /// Every file in one scroll, with none but the shown one's diff kept yet.
    pub(super) fn no_others(&self) -> AllFiles {
        AllFiles {
            order: Vec::new(),
            starts: vec![0],
            kept: HashMap::new(),
            asked: HashSet::new(),
            of: self.compared(),
            stale: false,
            shown: self.path().to_path_buf(),
            following: false,
        }
    }

    fn compared(&self) -> Compared {
        let (base, rev) = (self.base.clone(), self.rev.clone());
        (base, rev, self.ignore_whitespace)
    }

    /// The list item the shown file's first one is, after its header when every file shows.
    /// `None` when the file is not in the list.
    pub(super) fn first_item(&self) -> Option<usize> {
        match &self.all {
            None => Some(0),
            Some(all) => Some(all.starts[all.place(self.selected)?] + 1),
        }
    }

    /// How many list items the shown file takes: its header, its items, and a card in place of
    /// rows.
    fn length(&self) -> usize {
        1 + self.items.len() + usize::from(self.card().is_some())
    }

    /// The list items with an open box for text, under rows of any file listed, with what has
    /// the keys while one types in it.
    fn boxes(&self, cx: &App) -> Vec<(usize, FocusHandle)> {
        // The first item of file `file`, and its items.
        let listed = |file: usize| match &self.all {
            _ if file == self.selected => Some((self.first_item()?, &self.items)),
            None => None,
            Some(all) => {
                let kept = all.kept.get(&self.files.get(file)?.path)?;
                Some((all.starts[all.place(file)?] + 1, &kept.items))
            }
        };
        let mut boxes = Vec::new();
        if self.drafting.is_some()
            && let Some((first, items)) = listed(self.selected)
            && let Some(at) = items.iter().position(|item| *item == Item::Draft)
        {
            boxes.push((first + at, self.draft.focus_handle(cx)));
        }
        let threads = self.pull.as_ref().map_or(&[][..], |pull| &pull.threads);
        let edited = (self.pr.editing.as_ref())
            .filter(|(_, panel)| !panel)
            .and_then(|(id, _)| {
                let has = |thread: &ReviewThread| thread.comments.iter().any(|c| c.id == *id);
                Some((threads.iter().position(has)?, &self.pr.edit))
            });
        let replied = (self.pr.replying.filter(|_| !self.pr.reply_in_panel))
            .map(|thread| (thread, &self.pr.reply));
        for (thread, text) in edited.into_iter().chain(replied) {
            let at = threads.get(thread).and_then(|on| {
                let path = Path::new(&on.path);
                let (first, items) = listed(self.files.iter().position(|f| f.path == path)?)?;
                let at = items.iter().position(|item| match item {
                    Item::Threads(threads) | Item::Outdated(threads) => threads.contains(&thread),
                    _ => false,
                })?;
                Some(first + at)
            });
            boxes.extend(at.map(|at| (at, text.focus_handle(cx))));
        }
        boxes
    }

    /// Tells the list drawn which items have a box ([`Self::boxes`]): it goes on drawing one out
    /// of view while the box has the keys, which else go nowhere.
    pub(super) fn tell_boxes(&mut self, cx: &App) {
        let boxes = self.boxes(cx);
        if boxes == self.told {
            return;
        }
        let top = self.lines.logical_scroll_top();
        for (item, _) in std::mem::take(&mut self.told) {
            if !boxes.iter().any(|(at, _)| *at == item) {
                self.lines.splice(item..item + 1, 1);
            }
        }
        for (item, focus) in &boxes {
            (self.lines).splice_focusable(*item..item + 1, [Some(focus.clone())]);
        }
        self.lines.scroll_to(top);
        self.told = boxes;
    }

    /// Tells the list drawn that the shown file's items are new.
    pub(super) fn tell_list(&mut self) {
        self.told.clear();
        if self.all.is_none() {
            self.lines.reset(self.items.len());
        } else {
            self.tell_length(self.selected, self.length());
        }
    }

    /// Tells the list that file `index` has `length` items, all but its header new. The place
    /// in the file at the top of the view stays about where it was.
    fn tell_length(&mut self, index: usize, length: usize) {
        self.told.clear();
        let Some(all) = &mut self.all else {
            return;
        };
        let Some(place) = all.place(index) else {
            return;
        };
        let (start, end) = (all.starts[place], all.starts[place + 1]);
        let old = end - start;
        let top = self.lines.logical_scroll_top();
        self.lines.splice(start + 1..end, length - 1);
        for start in &mut all.starts[place + 1..] {
            *start = *start - old + length;
        }
        if (start + 1..end).contains(&top.item_ix) {
            self.lines.scroll_to(ListOffset {
                item_ix: top.item_ix.min(start + length - 1),
                offset_in_item: top.offset_in_item,
            });
        }
    }

    /// Makes file `index`'s fields the view's: with every file in one scroll those of the file
    /// shown before are kept, and this one's taken from those kept. Else only the index.
    pub(super) fn take_up(&mut self, index: usize, cx: &mut Context<Self>) {
        let path = self.files[index].path.clone();
        if self.all.as_ref().is_none_or(|all| all.shown == path) {
            self.selected = index;
            return;
        }
        if self.close_draft_kept(cx) {
            self.lay_out();
        }
        (self.anchor, self.columns, self.caret, self.press) = (None, None, None, None);
        self.typed.lines = false;
        // Read again when its diff was about to be.
        let old = self.loading == Some(self.selected);
        let length = self.length();
        let mut state = FileState::new();
        state.swap(self);
        self.selected = index;
        let Some(all) = &mut self.all else {
            return;
        };
        let left = std::mem::replace(&mut all.shown, path.clone());
        let listed = self.files.iter().find(|f| f.path == left);
        if let Some(file) = listed.filter(|_| state.loaded) {
            (state.length, state.old) = (length, old);
            state.changed = Some(file.clone());
            all.kept.insert(left, state);
        }
        if let Some(mut state) = all.kept.remove(&path) {
            state.swap(self);
        }
    }

    /// Runs `f` with file `index`'s kept fields as the view's, without the cursor, selection, or
    /// comment box, which are the shown file's. `None` when it is not computed.
    pub(super) fn with_kept<R>(
        &mut self,
        index: usize,
        f: impl FnOnce(&mut Self) -> R,
    ) -> Option<R> {
        let path = self.files.get(index)?.path.clone();
        let mut state = self.all.as_mut()?.kept.remove(&path)?;
        state.swap(self);
        let cursor = std::mem::replace(&mut self.cursor, usize::MAX);
        let shown = std::mem::replace(&mut self.selected, index);
        let selection = (self.anchor.take(), self.columns.take(), self.caret.take());
        let (drafting, at) = (self.drafting.take(), self.find.at.take());
        let result = f(self);
        (self.drafting, self.find.at) = (drafting, at);
        (self.anchor, self.columns, self.caret) = selection;
        (self.selected, self.cursor) = (shown, cursor);
        state.swap(self);
        self.all.as_mut()?.kept.insert(path, state);
        Some(result)
    }

    /// Whether file `index` is kept as it is now listed, and not folded when it was asked for.
    fn kept_fresh(&self, index: usize) -> bool {
        let file = self.files.get(index);
        let state = (self.all.as_ref()).and_then(|all| all.kept.get(&file?.path));
        state.is_some_and(|state| {
            let settled = !state.skipped || state.on_request;
            let on_request = file.is_some_and(|f| self.shown_folded.contains(&f.path));
            !state.old && (settled || !on_request) && state.changed.as_ref() == file
        })
    }

    /// Brings the list drawn in step with the files listed, the revisions compared, and what is
    /// under the kept files' rows.
    pub(super) fn sync_all(&mut self, cx: &mut Context<Self>) {
        if self.all.is_none() {
            return;
        }
        let compared = self.compared();
        let mut order = self.listed(cx);
        // One the filter leaves out still shows when it was gone to.
        if self.selected < self.files.len()
            && let Err(at) = order.binary_search(&self.selected)
        {
            order.insert(at, self.selected);
        }
        let Some(all) = &mut self.all else {
            return;
        };
        let moved = all.of != compared;
        if moved {
            all.of = compared;
            all.kept.clear();
            all.asked.clear();
            self.release_images(|_| false, cx);
        }
        let Some(all) = &self.all else {
            return;
        };
        let same = order.len() == all.order.len()
            && (order.iter().zip(&all.order))
                .all(|(&i, (was, path))| i == *was && self.files[i].path == *path);
        if moved || !same {
            self.relist(order);
            let listed: HashSet<PathBuf> = self.files.iter().map(|f| f.path.clone()).collect();
            self.release_images(|path| listed.contains(path), cx);
        }
        if self
            .all
            .as_mut()
            .is_some_and(|all| std::mem::take(&mut all.stale))
        {
            self.list_others();
        }
    }

    /// Lists the files `order` names, with the place at the top of the view kept there.
    fn relist(&mut self, order: Vec<usize>) {
        self.told.clear();
        let length = self.length();
        let top = self.lines.logical_scroll_top();
        let Some(all) = &mut self.all else {
            return;
        };
        let files: HashSet<&Path> = self.files.iter().map(|f| f.path.as_path()).collect();
        all.kept.retain(|path, _| files.contains(path.as_path()));
        let at = all.at(top.item_ix);
        let was = std::mem::take(&mut all.order);
        all.starts = vec![0];
        let mut count = 0;
        for index in order {
            let path = self.files[index].path.clone();
            count += match all.kept.get(&path) {
                _ if index == self.selected => length,
                Some(state) => state.length,
                None => UNLOADED,
            };
            all.starts.push(count);
            all.order.push((index, path));
        }
        self.lines.reset(count);
        // The file that was at the top, or the next one after it still listed.
        let Some((place, local)) = at else {
            return;
        };
        let places: HashMap<&Path, usize> = (all.order.iter().enumerate())
            .map(|(place, (_, path))| (path.as_path(), place))
            .collect();
        let next = (was[place..].iter().enumerate())
            .find_map(|(n, (_, path))| Some((n, *places.get(path.as_path())?)));
        if let Some((n, place)) = next {
            let (start, end) = (all.starts[place], all.starts[place + 1]);
            let (item_ix, offset_in_item) = match n {
                0 => ((start + local).min(end - 1), top.offset_in_item),
                _ => (start, px(0.)),
            };
            self.lines.scroll_to(ListOffset {
                item_ix,
                offset_in_item,
            });
        }
    }

    /// Notes that threads, highlights, or how rows are laid out changed, for the kept files too.
    pub(super) fn others_changed(&mut self) {
        if let Some(all) = &mut self.all {
            all.stale = true;
        }
    }

    /// Lists the items of the kept files again.
    fn list_others(&mut self) {
        for index in 0..self.files.len() {
            let listed = self.with_kept(index, |this| {
                let was = std::mem::take(&mut this.items);
                this.list_items();
                (this.items != was).then(|| this.length())
            });
            if let Some(Some(length)) = listed {
                self.set_length(index, length);
            }
        }
    }

    /// Takes `length` as kept file `index`'s, and tells the list.
    fn set_length(&mut self, index: usize, length: usize) {
        let path = &self.files[index].path;
        if let Some(state) = (self.all.as_mut()).and_then(|all| all.kept.get_mut(path)) {
            state.length = length;
        }
        self.tell_length(index, length);
    }

    /// The kept work tree files and their stamps when they were read, but for those to be read
    /// again.
    pub(super) fn other_stamps(&self) -> Vec<(PathBuf, Stamp)> {
        let kept = self.all.iter().flat_map(|all| &all.kept);
        kept.filter(|(_, state)| !state.old)
            .map(|(path, state)| (path.clone(), state.stamp))
            .collect()
    }

    /// Has the kept files `edited` computed again when they are drawn.
    pub(super) fn others_edited(&mut self, edited: &[PathBuf], cx: &mut Context<Self>) {
        for path in edited {
            if let Some(state) = (self.all.as_mut()).and_then(|all| all.kept.get_mut(path)) {
                state.old = true;
                cx.notify();
            }
        }
    }

    /// Shows kept file `index` at its first change, or its last when `at_last`. Returns false
    /// when its diff has to be computed.
    pub(super) fn show_kept(
        &mut self,
        index: usize,
        at_last: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if index == self.selected || !self.kept_fresh(index) {
            return false;
        }
        self.go_in(index, window, cx);
        self.sync_all(cx);
        let hunks = self.diff.hunks();
        let row = if at_last { hunks.last() } else { hunks.first() };
        self.jump_to(self.change_from(row.copied().unwrap_or(0)), window, cx);
        if !at_last {
            self.scroll_to_header();
        }
        self.find_arrived(window, cx);
        self.land(window, cx);
        true
    }

    /// Makes kept file `index` the shown one where it is, as for a click in it.
    fn go_in(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let kept = |all: &AllFiles| all.kept.contains_key(&self.files[index].path);
        if index == self.selected || !self.all.as_ref().is_some_and(kept) {
            return;
        }
        self.turn_to(index, cx);
        // One still being computed is not gone to after this.
        (self.loading, self.reloading) = (None, None);
        if let Some(all) = &mut self.all {
            all.following = false;
        }
        self.find_matches(cx);
        self.reveal_selected(cx);
        window.set_window_title(&self.title());
        cx.notify();
    }

    /// Scrolls the shown file's header to the top, when every file shows.
    pub(super) fn scroll_to_header(&self) {
        if let Some(first) = self.first_item().filter(|_| self.all.is_some()) {
            self.lines.scroll_to(ListOffset {
                item_ix: first - 1,
                offset_in_item: px(0.),
            });
        }
    }

    /// Notes when the list is scrolled with the wheel, for [`Self::follow_top`].
    pub(super) fn follow_scrolling(&self, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        // The list cannot be read or changed in here: it is being scrolled.
        self.lines.set_scroll_handler(move |_, _, cx| {
            let _ = view.update(cx, |this, cx| {
                if let Some(all) = &mut this.all {
                    all.following = true;
                    cx.notify();
                }
            });
        });
    }

    /// Stops the shown file from following the top of the view.
    pub(super) fn stop_following(&mut self) {
        if let Some(all) = &mut self.all {
            all.following = false;
        }
    }

    /// After the wheel moved the view, makes the file at its top the shown one, with the cursor
    /// on its first row in view. Not while text is selected or a comment written in the shown
    /// one, which keys still act on.
    pub(super) fn follow_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let held = self.anchor.is_some() || self.drafting.is_some() || self.loading.is_some();
        let Some(all) = self.all.as_ref().filter(|all| all.following && !held) else {
            return;
        };
        let Some((place, local)) = all.at(self.lines.logical_scroll_top().item_ix) else {
            return;
        };
        let index = all.order[place].0;
        if index == self.selected || !self.kept_fresh(index) {
            return;
        }
        self.go_in(index, window, cx);
        let below = self.items.iter().skip(local.saturating_sub(1));
        let row = below.into_iter().find_map(|item| match item {
            Item::Row(row) => Some(*row),
            Item::Pair(left, right) => left.or(*right),
            _ => None,
        });
        self.cursor = row.unwrap_or(self.cursor);
        if let Some(all) = &mut self.all {
            all.following = true;
        }
    }

    /// Computes file `index`'s diff off the UI thread and keeps it, unless it is being.
    fn compute_later(&mut self, index: usize, cx: &mut Context<Self>) {
        let file = self.files[index].clone();
        let Some(all) = &mut self.all else {
            return;
        };
        if !all.asked.insert(file.path.clone()) {
            return;
        }
        let folds = self.folds_unseen(&file);
        let on_request = self.shown_folded.contains(&file.path);
        let (how, compared) = (self.compute_for(&file), self.compared());
        let repo = self.repo.clone();
        let (wanted, (base, rev, _)) = (file.clone(), compared.clone());
        let computing = cx.background_spawn(async move {
            let (path, from) = (&wanted.path, wanted.from.as_deref());
            match folds {
                true => Computed::folded(&repo, path, rev.as_deref()),
                false => compute_prepared(&repo, path, from, &base, rev.as_deref(), how),
            }
        });
        cx.spawn(async move |this, cx| {
            let computed = computing.await;
            let _ = this.update(cx, |this, cx| {
                let state = FileState {
                    stamp: computed.stamp,
                    on_request,
                    changed: Some(file.clone()),
                    ..FileState::new()
                };
                this.images_changed(&file, cx);
                this.keep_computed(file, compared, state, computed);
                cx.notify();
            });
        })
        .detach();
    }

    /// Keeps `computed`, the diff of `file` in `compared`, in `state`, when both are still what the view
    /// has.
    fn keep_computed(
        &mut self,
        file: Changed,
        compared: Compared,
        mut state: FileState,
        computed: Computed,
    ) {
        let current = compared == self.compared();
        let index = self.files.iter().position(|f| *f == file);
        let Some(all) = self.all.as_mut().filter(|_| current) else {
            return;
        };
        all.asked.remove(&file.path);
        let Some(index) = index.filter(|&index| index != self.selected) else {
            return;
        };
        // Scrolled up into the placeholder, the view stays as far from the file's end.
        let top = self.lines.logical_scroll_top();
        let within = (all.at(top.item_ix)).is_some_and(|(place, local)| {
            all.order[place].0 == index && local == 1 && !all.kept.contains_key(&file.path)
        });
        let within = within && top.offset_in_item > px(0.);
        let folded = matches!(computed.diff, Ok(None));
        let (prepared, error) = Prepared::or_empty(computed.diff);
        state.cursor = prepared.diff.hunks().first().copied().unwrap_or(0);
        all.kept.insert(file.path.clone(), state);
        let length = self.with_kept(index, |this| {
            this.take_prepared(prepared, error, folded);
            this.list_items();
            this.length()
        });
        let length = length.unwrap_or(UNLOADED);
        self.set_length(index, length);
        let place = self.all.as_ref().and_then(|all| {
            let place = all.place(index)?;
            Some((all.starts[place], all.starts[place + 1]))
        });
        if let Some((start, end)) = place.filter(|_| within) {
            let left = (placeholder_rows(&file) as f32 - top.offset_in_item / PLACEHOLDER_ROW)
                .max(1.)
                .ceil() as usize;
            self.lines.scroll_to(ListOffset {
                item_ix: end.saturating_sub(left).max(start),
                offset_in_item: px(0.),
            });
        }
        self.drop_far();
    }

    /// How many files are between `path` and the one at the top of the view, with every file in
    /// one scroll; the furthest when it is not listed.
    pub(super) fn distance(&self, path: &Path) -> usize {
        let Some(all) = &self.all else {
            return 0;
        };
        let top = all.at(self.lines.logical_scroll_top().item_ix);
        let place = all.order.iter().position(|(_, listed)| listed == path);
        place.map_or(usize::MAX, |place| {
            place.abs_diff(top.map_or(0, |(top, _)| top))
        })
    }

    /// Drops the kept files furthest from the top of the view past [`KEPT`].
    fn drop_far(&mut self) {
        while let Some(all) = self.all.as_mut().filter(|all| all.kept.len() > KEPT) {
            let top = all.at(self.lines.logical_scroll_top().item_ix);
            let top = top.map_or(0, |(place, _)| place);
            let places = all.order.iter().enumerate();
            let far = places
                .filter(|(_, (_, path))| all.kept.contains_key(path))
                .max_by_key(|(place, _)| place.abs_diff(top))
                .map(|(_, (index, path))| (*index, path.clone()));
            match far {
                Some((index, path)) => {
                    all.kept.remove(&path);
                    self.tell_length(index, UNLOADED);
                }
                // Those left are of files the filter leaves out.
                None => all.kept.clear(),
            }
        }
    }

    /// What the shown file has in place of rows, with every file in one scroll.
    fn card(&self) -> Option<Card> {
        self.all.as_ref()?;
        let file = self.files.get(self.selected)?;
        if !self.loaded {
            return Some(Card::Loading);
        }
        if let Some(error) = &self.error {
            return Some(Card::Says(error.clone()));
        }
        if images::is_image(file) {
            return Some(Card::Image);
        }
        match self.folded()? {
            why if file.binary || self.diff.unseen.is_some() => Some(Card::Says(why.into())),
            why => Some(Card::Folded(why)),
        }
    }

    /// Item `i` of the list drawn.
    pub(super) fn list_item(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(all) = &self.all else {
            return self.item(i, cx);
        };
        let place = all.at(i).map(|(place, local)| (all.order[place].0, local));
        let Some((index, local)) = place.filter(|(index, _)| *index < self.files.len()) else {
            return div().into_any_element();
        };
        let drawn = if local == 0 {
            self.file_header(index, cx)
        } else if index == self.selected {
            self.file_part(local - 1, window, cx)
        } else {
            if !self.kept_fresh(index) {
                self.compute_later(index, cx);
            }
            let sought = (self.find.open).then(|| self.find.sought.clone());
            let kept = self.with_kept(index, |this| {
                if let Some(sought) = sought.filter(|sought| *sought != this.find.sought) {
                    this.find_here(sought);
                }
                this.file_part(local - 1, window, cx)
            });
            kept.unwrap_or_else(|| self.loading_card(index, cx))
        };
        // The file pressed in becomes the shown one before its row takes the press.
        div()
            .id(SharedString::from(format!("all-{index}-{local}")))
            .debug_selector(move || format!("file-{index}-item-{local}"))
            .w_full()
            .when(local > 0, |d| {
                d.capture_any_mouse_down(
                    cx.listener(move |this, _, window, cx| this.go_in(index, window, cx)),
                )
            })
            .child(drawn)
            .into_any_element()
    }

    /// Item `i` of the shown file's, or the card after them.
    fn file_part(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if i < self.items.len() {
            return self.item(i, cx);
        }
        let (says, button) = match self.card() {
            None | Some(Card::Loading) => return self.loading_card(self.selected, cx),
            Some(Card::Says(says)) => (says, None),
            Some(Card::Folded(why)) => {
                let button = Button::new("show-folded")
                    .debug_selector(|| "show-folded".into())
                    .label("Show diff")
                    .on_click(cx.listener(|this, _, window, cx| this.show_folded(window, cx)));
                (why.to_owned(), Some(button))
            }
            Some(Card::Image) => {
                self.want_images(cx);
                let Some(images) = self.images() else {
                    return self.loading_card(self.selected, cx);
                };
                let theme = cx.theme();
                let (font, size) = (theme.font_family.clone(), theme.font_size);
                return v_flex()
                    .h(images::CARD)
                    .font_family(font)
                    .text_size(size)
                    .child(self.draw_images(images, window, cx))
                    .into_any_element();
            }
        };
        let theme = cx.theme();
        h_flex()
            .px_3()
            .py_2()
            .gap_2()
            .font_family(theme.font_family.clone())
            .text_size(theme.font_size)
            .text_color(theme.muted_foreground)
            .child(says)
            .children(button.map(|button| button.small()))
            .into_any_element()
    }

    /// What file `index` shows until its diff is computed: about its height.
    fn loading_card(&self, index: usize, cx: &App) -> AnyElement {
        let rows = self.files.get(index).map_or(1, placeholder_rows);
        div()
            .h(PLACEHOLDER_ROW * rows as f32)
            .px_3()
            .text_color(cx.theme().muted_foreground)
            .child("Loading...")
            .into_any_element()
    }

    /// The header of the file at the top of the view, kept there while its own is scrolled
    /// past.
    pub(super) fn top_header(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let all = self.all.as_ref()?;
        let top = self.lines.logical_scroll_top();
        let (place, local) = all.at(top.item_ix)?;
        if local == 0 && top.offset_in_item <= px(0.) {
            return None;
        }
        let header = self.file_header(all.order[place].0, cx);
        Some(
            div()
                .id("top-header")
                .debug_selector(|| "top-header".into())
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .occlude()
                .child(header)
                .into_any_element(),
        )
    }

    /// File `index`'s header: its path, after the one it was renamed from, its counts of
    /// changed lines, and buttons. A click goes to the file's start.
    fn file_header(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let file = &self.files[index];
        let (muted, green, red) = (theme.muted_foreground, theme.success, theme.red);
        let path = match &file.from {
            Some(from) => {
                let old = crate::chrome::moved_from(from, &file.path);
                format!("{old} -> {}", path_text(&file.path))
            }
            None => path_text(&file.path),
        };
        let count =
            |color, count: String| div().flex_none().text_xs().text_color(color).child(count);
        let comments = self.pull.is_some() && self.takes_comments();
        let comment = comments.then(|| {
            Button::new(("comment-file", index))
                .debug_selector(move || format!("comment-file-{index}"))
                .outline()
                .xsmall()
                .label("Comment on file")
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.go_in(index, window, cx);
                    if this.selected == index {
                        let result = this.open_file_draft(window, cx);
                        this.report(result, cx);
                    }
                }))
        });
        h_flex()
            .id(("file-header", index))
            .debug_selector(move || format!("file-header-{index}"))
            .w_full()
            .h(px(HEADER))
            .px_3()
            .gap_2()
            .bg(theme.title_bar)
            .border_y_1()
            .border_color(theme.border)
            .font_family(theme.font_family.clone())
            .text_size(theme.font_size)
            .cursor_pointer()
            .child(div().truncate_path().child(path))
            .when(!file.binary, |d| {
                d.child(count(green, format!("+{}", file.additions)))
                    .child(count(red, format!("-{}", file.deletions)))
            })
            .when(file.generated, |d| {
                d.child(crate::chrome::chip("gen", muted))
            })
            .children(file.mode.map(|mode| crate::chrome::chip(mode, muted)))
            .child(div().flex_1())
            .children(comment)
            .children(self.viewed_button(index, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                match index == this.selected {
                    true => this.scroll_to_header(),
                    false => this.select_later(index, false, window, cx),
                }
                cx.notify();
            }))
            .into_any_element()
    }
}

/// The height of a row in a placeholder.
const PLACEHOLDER_ROW: Pixels = px(20.);

/// About how many rows `file`'s diff has: its changed lines and some around them.
fn placeholder_rows(file: &Changed) -> usize {
    if images::is_image(file) {
        return (images::CARD / PLACEHOLDER_ROW) as usize;
    }
    match file.binary || file.generated || file.left_out {
        true => 2,
        false => (file.additions + file.deletions).min(LARGE_LINES) + 2 * CONTEXT,
    }
}
