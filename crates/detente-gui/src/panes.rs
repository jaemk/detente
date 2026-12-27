//! Going from a pane to the one beside it (WORKSP-2).

use gpui::{Bounds, Context, Window, point, size};

use crate::workspace::{Node, View, Workspace};
use detente_core::command::Direction;

/// Where a pane is from another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Beside {
    Left,
    Right,
    Above,
    Below,
}

/// How far two edges that touch can be apart, of a window 1 wide and high.
const TOUCHES: f32 = 0.001;

impl Workspace {
    /// The panes of `node`, which has `room` of the window, each with its own.
    fn pane_places(
        &self,
        node: &Node,
        room: Bounds<f32>,
        cx: &gpui::App,
        out: &mut Vec<(u64, Bounds<f32>)>,
    ) {
        let (id, direction, children) = match node {
            Node::Pane(pane) => return out.push((pane.id, room)),
            Node::Split {
                id,
                direction,
                children,
            } => (id, direction, children),
        };
        let sizes = (self.splits.get(id)).map(|state| state.read(cx).sizes().clone());
        let sizes: Vec<f32> = (sizes.iter().flatten())
            .map(|size| f32::from(*size))
            .collect();
        let all: f32 = sizes.iter().sum();
        // Even until they are laid out.
        let laid = sizes.len() == children.len() && all > 0.;
        let mut at = 0.;
        for (n, child) in children.iter().enumerate() {
            let part = match laid {
                true => sizes[n] / all,
                false => 1. / children.len() as f32,
            };
            let (origin, own) = (room.origin, room.size);
            let room = match direction {
                Direction::Row => Bounds::new(
                    point(origin.x + at * own.width, origin.y),
                    size(part * own.width, own.height),
                ),
                Direction::Column => Bounds::new(
                    point(origin.x, origin.y + at * own.height),
                    size(own.width, part * own.height),
                ),
            };
            self.pane_places(child, room, cx, out);
            at += part;
        }
    }

    /// The pane beside the focused one on `side`: of several, the one used last, else the first.
    pub fn pane_beside(&self, side: Beside, cx: &gpui::App) -> Option<u64> {
        let mut places = Vec::new();
        let whole = Bounds::new(point(0., 0.), size(1., 1.));
        self.pane_places(&self.root, whole, cx, &mut places);
        let (_, from) = *places.iter().find(|(id, _)| *id == self.focused)?;
        let touch = |a: f32, b: f32| (a - b).abs() < TOUCHES;
        // How much of an edge two ranges share.
        let shares = |a: (f32, f32), b: (f32, f32)| a.1.min(b.1) - a.0.max(b.0) > TOUCHES;
        let beside = |to: &Bounds<f32>| {
            let across = match side {
                Beside::Left => touch(to.right(), from.left()),
                Beside::Right => touch(to.left(), from.right()),
                Beside::Above => touch(to.bottom(), from.top()),
                Beside::Below => touch(to.top(), from.bottom()),
            };
            let along = match side {
                Beside::Left | Beside::Right => {
                    shares((to.top(), to.bottom()), (from.top(), from.bottom()))
                }
                Beside::Above | Beside::Below => {
                    shares((to.left(), to.right()), (from.left(), from.right()))
                }
            };
            across && along
        };
        let found: Vec<u64> = (places.iter())
            .filter(|(_, to)| beside(to))
            .map(|(id, _)| *id)
            .collect();
        (self.visited.iter().rev())
            .filter_map(|view| Some(self.place_of(*view)?.0))
            .find(|pane| found.contains(pane))
            .or(found.first().copied())
    }

    /// Goes to the pane on `side` of the focused one, and from the leftmost to the file tree, from
    /// which right goes back. With none there, nothing moves.
    pub fn focus_beside(&mut self, side: Beside, window: &mut Window, cx: &mut Context<Self>) {
        if self.tree_focus(cx).is_focused(window) {
            if side == Beside::Right {
                self.focus_pane(0, window, cx);
            }
            return;
        }
        if let Some(pane) = self.pane_beside(side, cx) {
            let shown = self.panes().into_iter().find(|p| p.id == pane);
            let index = shown.map_or(0, |pane| pane.active);
            return self.activate(pane, index, window, cx);
        }
        // Over a diff its changed files are listed in the tree's place.
        let files = matches!(self.active_view(), Some(View::Diff(_))) && !self.tree.all_files;
        if side == Beside::Left && !self.tree.hidden && !files {
            self.focus_file_tree(window, cx);
        }
    }
}
