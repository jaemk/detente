//! The rows the shown file's regions are drawn in: one for each, and more for a changed region
//! longer than [`ROW_LINES`], so that only what is near the viewport is laid out (ARCH-5).

use std::ops::Range;

use detente_core::resolution::{FileResolution, Region};

use super::ConflictView;
use super::display::ROW_LINES;

/// The first row of each region of `file`, then how many rows there are in all. A region has as
/// many as its longest side needs, the base's too when `base` shows.
fn split(file: &FileResolution, base: bool) -> Vec<usize> {
    let mut starts = vec![0];
    let mut count = 0;
    for region in &file.regions {
        count += match region {
            // Collapsed when it is long.
            Region::Unchanged(_) => 1,
            _ => {
                let lines = |text: &str| text.lines().count();
                let result = region.result().map_or(0, |text| lines(&text));
                let base = if base { lines(region.base()) } else { 0 };
                let sides = lines(region.ours()).max(lines(region.theirs()));
                sides.max(result).max(base).div_ceil(ROW_LINES).max(1)
            }
        };
        starts.push(count);
    }
    starts
}

impl ConflictView {
    fn row_starts(&self) -> Vec<usize> {
        let file = self.session.files.get(self.file);
        file.map_or_else(|| vec![0], |file| split(file, self.show_base))
    }

    /// Starts over with the rows of the file shown.
    pub(super) fn reset_rows(&mut self) {
        self.starts = self.row_starts();
        self.rows.reset(self.starts[self.starts.len() - 1]);
    }

    /// Splits the regions into rows again: a region whose text got longer or shorter may need
    /// more or fewer. The other rows keep their heights, and the scroll its place.
    pub(super) fn split_rows(&mut self) {
        let new = self.row_starts();
        let old = std::mem::replace(&mut self.starts, new);
        let new = &self.starts;
        if old == *new {
            return;
        }
        let (all, now) = (old[old.len() - 1], new[new.len() - 1]);
        let same = (old.iter().zip(new)).take_while(|(a, b)| a == b).count();
        let from = old[same - 1];
        let same = (old.iter().rev().zip(new.iter().rev()))
            .take_while(|(a, b)| all - **a == now - **b)
            .count();
        let after = (all - old[old.len() - same]).min(all.min(now) - from);
        self.rows.splice(from..all - after, now - after - from);
    }

    /// The rows of region `region`.
    pub(super) fn rows_of(&self, region: usize) -> Range<usize> {
        let at = |i: usize| self.starts.get(i).or(self.starts.last()).copied();
        at(region).unwrap_or(0)..at(region + 1).unwrap_or(0)
    }

    /// The row line `line` (from 0) of region `region` is in.
    pub(super) fn row_at(&self, region: usize, line: usize) -> usize {
        let rows = self.rows_of(region);
        (rows.start + line / ROW_LINES).min(rows.end.saturating_sub(1))
    }

    /// The region row `row` is of, and which of its rows it is.
    pub(super) fn region_at(&self, row: usize) -> (usize, usize) {
        let region = self.starts.partition_point(|&start| start <= row) - 1;
        (region, row - self.starts[region])
    }
}
