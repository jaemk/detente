//! Code a diff moves (REVIEW-3, `detente_core::moved`): each block has a line over it at both
//! ends that says where the other is and goes there, and only its edits are colored.

use std::collections::HashSet;

use detente_core::moved::{Moved, Place};

use super::declarations::Landing;
use super::*;

/// The most lines a diff changes for its moves to be looked for.
const MOST_LINES: usize = 200_000;

/// The moves at one end in the shown file.
#[derive(Debug, Default)]
pub(super) struct MovedRows {
    /// The first row of each block, which of the diff's moves it is, and whether it is where
    /// the block was.
    blocks: Vec<(Range<usize>, usize, bool)>,
    /// The rows of lines that only moved.
    same: HashSet<usize>,
    /// The words that differ in the rows of lines edited.
    words: HashMap<usize, Vec<Range<usize>>>,
}

impl DiffView {
    /// Looks for what the diff moves, off the UI thread: it shows once it is found.
    pub(super) fn find_moves(&mut self, cx: &mut Context<Self>) {
        let count = |lines: fn(&Changed) -> usize| self.files.iter().map(lines).sum::<usize>();
        let (added, removed) = (count(|file| file.additions), count(|file| file.deletions));
        if added == 0 || removed == 0 || added + removed > MOST_LINES {
            self.moves = Vec::new();
            self.finding_moves = Task::ready(());
            return;
        }
        let (repo, scope) = (self.repo.clone(), self.scope.clone());
        let (base, rev) = (self.base.clone(), self.rev.clone());
        // What is generated moves as its source does.
        let generated: HashSet<PathBuf> = (self.files.iter())
            .filter(|file| file.generated)
            .map(|file| file.path.clone())
            .collect();
        let found = cx.background_spawn(async move {
            let mut hunks = repo.hunks(&base, rev.as_deref(), scope.as_deref())?;
            hunks.retain(|hunk| !generated.contains(&hunk.path));
            Ok::<_, detente_core::git::Error>(detente_core::moved::moved(&hunks))
        });
        self.finding_moves = cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| match found {
                // Those of the diff that was showed until now.
                Ok(moves) if moves == this.moves => {}
                Ok(moves) => {
                    this.moves = moves;
                    this.lay_out();
                    cx.notify();
                }
                // The diff shows all the same.
                Err(error) => log::info!("could not look for moved code: {error}"),
            });
        });
    }

    /// Finds the rows of the shown file that are of a move.
    pub(super) fn find_moved_rows(&mut self) {
        self.moved = MovedRows::default();
        let path = self.path().to_path_buf();
        let here = |place: &Place| place.path == path;
        if !self.moves.iter().any(|m| here(&m.from) || here(&m.to)) {
            return;
        }
        let (mut olds, mut news) = (HashMap::new(), HashMap::new());
        for (row, line) in self.diff.rows.iter().enumerate() {
            match line {
                Row::Removed { old } => olds.insert(*old, row),
                Row::Added { new } => news.insert(*new, row),
                Row::Same { .. } => None,
            };
        }
        for (index, moved) in self.moves.iter().enumerate() {
            for was in [true, false] {
                let (place, rows) = match was {
                    true => (&moved.from, &olds),
                    false => (&moved.to, &news),
                };
                if !here(place) {
                    continue;
                }
                let at = place.lines.clone().filter_map(|line| rows.get(&line));
                let (Some(first), Some(last)) = (at.clone().min(), at.max()) else {
                    continue;
                };
                self.moved.blocks.push((*first..last + 1, index, was));
                let same = moved.same.iter().map(|(o, n)| if was { o } else { n });
                (self.moved.same).extend(same.filter_map(|line| rows.get(line)));
                for edit in &moved.edited {
                    let (line, words) = if was { &edit.old } else { &edit.new };
                    if let Some(row) = rows.get(line) {
                        self.moved.words.insert(*row, words.clone());
                    }
                }
            }
        }
    }

    /// The block that begins at `row`: which of the diff's moves it is, and whether it is where
    /// the block was.
    pub(super) fn block_at(&self, row: usize) -> Option<(usize, bool)> {
        let mut blocks = self.moved.blocks.iter();
        let (_, index, was) = blocks.find(|(rows, ..)| rows.start == row)?;
        Some((*index, *was))
    }

    /// Whether the line of `row` only moved.
    pub fn is_moved(&self, row: usize) -> bool {
        self.moved.same.contains(&row)
    }

    /// The words that differ in `row` from its line's other version.
    pub(super) fn words_of(&self, row: usize) -> &[Range<usize>] {
        if self.is_moved(row) {
            return &[];
        }
        let moved = self.moved.words.get(&row);
        moved
            .or_else(|| self.words.get(row))
            .map_or(&[], |words| words)
    }

    /// What the line over an end of move `index` says: the end it `was` at names the one it is
    /// at now.
    pub fn moved_label(&self, index: usize, was: bool) -> Option<String> {
        let Moved {
            from, to, edited, ..
        } = self.moves.get(index)?;
        let (word, other) = if was { ("to", to) } else { ("from", from) };
        let file = match from.path == to.path {
            true => String::new(),
            false => format!("{}, ", other.path.display()),
        };
        let (first, last) = (other.lines.start, other.lines.end - 1);
        let edits = match edited.len() {
            0 => String::new(),
            1 => ", 1 line edited".into(),
            count => format!(", {count} lines edited"),
        };
        Some(format!("Moved {word} {file}lines {first}-{last}{edits}"))
    }

    /// Goes from an end of move `index` to the other: from where it `was` to where it is.
    pub(super) fn go_to_other_end(
        &mut self,
        index: usize,
        was: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(moved) = self.moves.get(index) else {
            return;
        };
        let (place, row) = match was {
            true => {
                let new = moved.to.lines.start;
                (&moved.to, Row::Added { new })
            }
            false => {
                let old = moved.from.lines.start;
                (&moved.from, Row::Removed { old })
            }
        };
        match self.files.iter().position(|file| file.path == place.path) {
            Some(file) => self.go_to_landing(file, Landing::Row(row), window, cx),
            None => self.say_done(format!("{} is not listed", place.path.display()), cx),
        }
    }

    /// Goes to the other end of the move the cursor is in.
    pub fn follow_move(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let cursor = self.cursor;
        let mut blocks = self.moved.blocks.iter();
        let block = blocks.find(|(rows, ..)| rows.contains(&cursor));
        let (_, index, was) = block.ok_or("no moved code at the cursor")?;
        self.go_to_other_end(*index, *was, window, cx);
        Ok(())
    }

    /// The line over an end of move `index`.
    pub(super) fn moved_row(&self, index: usize, was: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.list_active);
        let label = self.moved_label(index, was).unwrap_or_default();
        h_flex()
            .id(("moved", index * 2 + usize::from(was)))
            .debug_selector(move || format!("moved-{}-{index}", if was { "from" } else { "to" }))
            .w_full()
            .py_0p5()
            .pl(px(83.))
            .gap_1()
            .bg(theme.muted.opacity(0.5))
            .text_color(muted)
            .cursor_pointer()
            .hover(|d| d.bg(hover))
            .child(Icon::from(IconName::ArrowRight).xsmall())
            .child(div().min_w_0().truncate().child(label))
            .tooltip(|window, cx| {
                gpui::component::tooltip::Tooltip::new("Go there").build(window, cx)
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.go_to_other_end(index, was, window, cx);
            }))
            .into_any_element()
    }
}
