//! The ids agents name things by. Each kind is counted for the whole app: an id given out is of
//! nothing else later, also in a window made after the first one closed.

use gpui::{App, Global};

/// What is counted on its own.
#[derive(Clone, Copy)]
pub(crate) enum Counted {
    Question,
    Tour,
    Finding,
    Patch,
    Highlight,
}

/// The last id of each [`Counted`].
#[derive(Default)]
struct Last([u64; 5]);

impl Global for Last {}

/// The next id of its kind, from 1.
pub(crate) fn next(of: Counted, cx: &mut App) -> u64 {
    let last = &mut cx.default_global::<Last>().0[of as usize];
    *last += 1;
    *last
}
