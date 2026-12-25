//! The rows below the canvas: a closed row gives its height to the canvas, and takes it back when it reopens.
//!
//! A split holds shares or lengths of its own room, so what a row is high follows from the area's height and the
//! panels' limits. Only the renderer knows both: it notes the heights it drew on the workspace
//! ([`Workspace::note_row_heights`](super::Workspace::note_row_heights)). Without a note a close or reopen changes no
//! split, and the neighbour in the split takes or gives the room.

use std::sync::{Arc, Mutex, PoisonError};

use crate::flow::Axis;

use super::{edit::tree_panels, node::Node, split::SplitSize};

/// The heights the renderer last drew the rows at. The clones of a workspace share the note; an edit gives the edited
/// workspace a note of its own.
#[derive(Clone, Debug)]
pub(super) struct RowNote<P>(Arc<Mutex<Option<RowHeights<P>>>>);

impl<P> Default for RowNote<P> {
    fn default() -> Self {
        Self::new(None)
    }
}

impl<P> RowNote<P> {
    pub(super) fn new(heights: Option<RowHeights<P>>) -> Self {
        Self(Arc::new(Mutex::new(heights)))
    }

    pub(super) fn set(&self, heights: RowHeights<P>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(heights);
    }
}

impl<P: Clone> RowNote<P> {
    pub(super) fn get(&self) -> Option<RowHeights<P>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// The heights of a docked tree as drawn, in points.
#[derive(Clone, Debug)]
pub(super) struct RowHeights<P> {
    /// The height of the whole tree.
    pub(super) area: f32,
    /// The room between two rows.
    pub(super) gap: f32,
    /// The height of each panel's group. A dock's panels have none.
    pub(super) groups: Vec<(P, f32)>,
}

fn holds<P>(node: &Node<P>, test: &dyn Fn(&P) -> bool) -> bool {
    tree_panels(node).into_iter().any(test)
}

/// Whether `panel` is alone in a row below the canvas: a group with nothing beside it, under the panel `canvas` names.
fn is_row<P: PartialEq>(root: &Node<P>, panel: &P, canvas: &dyn Fn(&P) -> bool) -> bool {
    let mut node = root;
    let mut below = false;
    while let Node::Split { axis, first, second, .. } = node {
        let lower = holds(second, &|p| p == panel);
        let (own, other) = if lower { (second, first) } else { (first, second) };
        if below {
            if *axis != Axis::Y {
                return false;
            }
        } else if !holds(own, canvas) {
            if !lower || *axis != Axis::Y || !holds(other, canvas) {
                return false;
            }
            below = true;
        }
        node = own;
    }
    below && matches!(tree_panels(node)[..], [only] if only == panel)
}

impl<P: Clone + PartialEq> RowHeights<P> {
    fn group(&self, panel: &P) -> Option<f32> {
        self.groups.iter().find(|(p, _)| p == panel).map(|(_, height)| *height)
    }

    /// The height of `panel`'s row below the canvas; `None` when it is not alone in one.
    pub(super) fn row(&self, root: &Node<P>, panel: &P, canvas: &dyn Fn(&P) -> bool) -> Option<f32> {
        self.group(panel).filter(|_| is_row(root, panel, canvas))
    }

    /// Notes that `panel`'s group is `height` high.
    pub(super) fn set(&mut self, panel: P, height: f32) {
        self.groups.retain(|(p, _)| *p != panel);
        self.groups.push((panel, height));
    }

    fn extent(&self, node: &Node<P>) -> Option<f32> {
        match node {
            Node::Split { axis: Axis::Y, first, second, .. } => Some(self.extent(first)? + self.gap + self.extent(second)?),
            Node::Split { first, second, .. } => self.extent(first).or_else(|| self.extent(second)),
            leaf => tree_panels(leaf).into_iter().find_map(|panel| self.group(panel)),
        }
    }

    /// `root` with every row above and below the canvas at its noted height and the canvas in the room they leave.
    /// Splits with the canvas on both sides keep their size, and so do the splits of a side without a note. Each
    /// vertical split with the canvas on one side gives the other side its noted height and the canvas the rest; the
    /// vertical splits inside the side without the canvas share its room as the noted heights of their two sides do.
    /// `None` when a row has no note.
    pub(super) fn settled(&self, root: &Node<P>, canvas: &dyn Fn(&P) -> bool) -> Option<Node<P>> {
        let mut settled = root.clone();
        self.settle(&mut settled, self.area, canvas)?;
        Some(settled)
    }

    fn settle(&self, node: &mut Node<P>, height: f32, canvas: &dyn Fn(&P) -> bool) -> Option<()> {
        let Node::Split { axis, size, first, second } = node else { return Some(()) };
        let sides = (holds(first, canvas), holds(second, canvas));
        if *axis != Axis::Y {
            if sides.0 {
                self.settle(first, height, canvas)?;
            }
            if sides.1 {
                self.settle(second, height, canvas)?;
            }
            return Some(());
        }
        let (own, other) = match sides {
            (true, false) => (first, second),
            (false, true) => (second, first),
            _ => return Some(()),
        };
        let available = height - self.gap;
        let left = (available - self.extent(other)?).max(0.0);
        *size = resized(*size, if sides.0 { left } else { available - left }, available)?;
        self.fit(other);
        self.settle(own, left, canvas)
    }

    /// Sets each vertical split of `node` to share its room as the noted heights of its two sides do, and goes on
    /// in both children; a split whose sides have no note keeps its size.
    fn fit(&self, node: &mut Node<P>) {
        let Node::Split { axis, size, first, second } = node else { return };
        if *axis == Axis::Y
            && let (Some(top), Some(bottom)) = (self.extent(first), self.extent(second))
            && let Some(fitted) = resized(*size, top, top + bottom)
        {
            *size = fitted;
        }
        self.fit(first);
        self.fit(second);
    }
}

/// `size` in its own mode for a first child of `first` out of `available` points.
fn resized(size: SplitSize, first: f32, available: f32) -> Option<SplitSize> {
    if !(available > 0.0 && available.is_finite() && first.is_finite()) {
        return None;
    }
    Some(match size {
        SplitSize::Ratio(_) => SplitSize::Ratio((first / available).clamp(0.0, 1.0)),
        SplitSize::FixedFirst(_) => SplitSize::FixedFirst(first),
        SplitSize::FixedSecond(_) => SplitSize::FixedSecond((available - first).max(0.0)),
    })
}
