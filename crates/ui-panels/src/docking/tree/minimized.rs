//! Rows under the canvas that are minimized to their tab strip.
//!
//! A layout keeps the split sizes of its open rows, so a minimized row opens again at the height it had. What shows is
//! a tree of its own: each minimized row at the strip's height, every other row at its open height and the canvas in
//! the room they leave. A drag of a divider moves that tree's sizes, which go back into the layout with the minimized
//! rows at their open heights.

use super::{Bounds, FrameRules, Frames, GroupFrame, SizeLimits, Sizer, apply_sizes, extent, push_size};
use crate::docking::targets::DockSizes;
use craft_behavior::Axis;
use craft_behavior::dock::{Node, SplitSize, node_at, tree_panels};
use egui::Rect;
use std::collections::HashMap;

/// The height of the row at a path, given the height it is laid out at.
type RowHeight<'a> = dyn Fn(&[bool], f32) -> f32 + 'a;

/// What [`Sizer::settle`] finds: the splits it sizes and the tab groups that are rows under the canvas, each with the
/// height it is laid out at.
#[derive(Default)]
struct Settled {
    sizes: Vec<(Vec<bool>, SplitSize)>,
    /// The height each split in `sizes` shares between its two children, by its path.
    available: HashMap<Vec<bool>, f32>,
    rows: Vec<(Vec<bool>, f32)>,
}

impl Settled {
    /// Notes the size of the split at `path` whose first child is `first` of `available` points.
    fn push(&mut self, path: &[bool], size: SplitSize, first: f32, available: f32) {
        let before = self.sizes.len();
        push_size(path, size, first, available, &mut self.sizes);
        if self.sizes.len() > before {
            self.available.insert(path.to_vec(), available);
        }
    }

    /// Whether the split at `path` has the size of `other` here and shares out the same height.
    fn same_as(&self, other: &Settled, path: &[bool], size: SplitSize) -> bool {
        let height = |settled: &Settled| settled.available.get(path).copied();
        self.sizes.iter().any(|(own, before)| own == path && same_size(*before, size))
            && matches!((height(self), height(other)), (Some(a), Some(b)) if (a - b).abs() < 1e-2)
    }
}

/// A docked tree with minimized rows, as it shows.
pub(super) struct Shown<P> {
    pub(super) root: Node<P>,
    /// The open height of each minimized row.
    open: HashMap<Vec<bool>, f32>,
    /// The splits whose sizes differ from the layout's.
    settled: Vec<Vec<bool>>,
}

fn is_minimized<P>(node: &Node<P>) -> bool {
    match node {
        Node::Split { first, second, .. } => is_minimized(first) || is_minimized(second),
        Node::Tabs { minimized, .. } => *minimized,
        _ => false,
    }
}

/// Opens every tab group of `node` whose path `rows` does not hold.
fn open_others<P>(node: &mut Node<P>, path: &mut Vec<bool>, rows: &HashMap<Vec<bool>, f32>) {
    match node {
        Node::Split { first, second, .. } => {
            for (second_child, child) in [(false, first), (true, second)] {
                path.push(second_child);
                open_others(child, path, rows);
                path.pop();
            }
        }
        Node::Tabs { minimized, .. } => *minimized &= rows.contains_key(path.as_slice()),
        _ => {}
    }
}

impl<P: Clone> Shown<P> {
    /// `root` as it shows in `rect`; `None` when nothing in it is minimized, so it shows as it is.
    pub(super) fn of(root: &Node<P>, rect: Rect, sizes: &DockSizes, rules: &FrameRules<'_, P>) -> Option<Self> {
        if !is_minimized(root) {
            return None;
        }
        let minimized = |path: &[bool]| node_at(root, path).is_some_and(is_minimized);
        let strip = |path: &[bool], height: f32| if minimized(path) { height.min(sizes.strip) } else { height };
        let Settled { sizes: edits, rows, .. } = Sizer { rules, sizes, strips: false }.settled((root, rect), &strip);
        let open: HashMap<_, _> = rows.into_iter().filter(|(path, _)| minimized(path)).collect();
        let mut shown = root.clone();
        open_others(&mut shown, &mut Vec::new(), &open);
        apply_sizes(&mut shown, &edits);
        Some(Shown { root: shown, open, settled: edits.into_iter().map(|(path, _)| path).collect() })
    }

    /// `edits`, sizes for the splits of the tree as it shows, as sizes for the layout: the minimized rows keep their
    /// open heights, less what would leave the canvas under its least height once they open. A split the edits leave
    /// wholly as it was, in its size and in the height it shares out, keeps the size the layout has, also where that
    /// size is held at a limit on screen; one the drag makes higher or lower gets the size it shows.
    pub(super) fn reopened(
        &self,
        edits: Vec<(Vec<bool>, SplitSize)>,
        rect: Rect,
        sizes: &DockSizes,
        rules: &FrameRules<'_, P>,
    ) -> Vec<(Vec<bool>, SplitSize)> {
        if !edits.iter().any(|(path, _)| self.settled.contains(path)) {
            return edits;
        }
        let mut dragged = self.root.clone();
        apply_sizes(&mut dragged, &edits);
        let reopened = self.open_sizes(&dragged, rect, sizes, rules);
        let unmoved = self.open_sizes(&self.root, rect, sizes, rules);
        let others: Vec<_> = edits.into_iter().filter(|(path, _)| reopened.sizes.iter().all(|(own, _)| own != path)).collect();
        let mut kept: Vec<_> = reopened.sizes.iter().filter(|(path, size)| !unmoved.same_as(&reopened, path, *size)).cloned().collect();
        kept.extend(others);
        kept
    }

    /// The sizes that give the layout `shown`, a tree as it shows in `rect`, with every minimized row open.
    fn open_sizes(&self, shown: &Node<P>, rect: Rect, sizes: &DockSizes, rules: &FrameRules<'_, P>) -> Settled {
        let sizer = Sizer { rules, sizes, strips: true };
        let mut frames = Frames::default();
        sizer.collect(shown, rect, &mut Vec::new(), &mut frames);
        let canvases: Vec<_> = frames.groups.iter().filter(|group| sizer.holds_stripless(group.node)).collect();
        // A row takes its room from the canvases of its own branch: those in the first child of the split nearest it that
        // has a canvas there and the row in its second one (`at` is its depth).
        let suppliers = self.open.keys().map(|row| {
            let of = |at: usize| -> Vec<&[bool]> {
                let paths = canvases.iter().map(|group| group.path.as_slice());
                paths.filter(|path| path.len() > at && path[..at] == row[..at] && !path[at]).collect()
            };
            let nearest = (0..row.len()).rev().filter(|&at| row[at]).map(of).find(|paths| !paths.is_empty());
            (row.as_slice(), nearest.unwrap_or_default())
        });
        let suppliers: HashMap<&[bool], Vec<&[bool]>> = suppliers.collect();
        // The room each canvas can give, and what all the rows it supplies would take of it.
        let mut budgets: HashMap<&[bool], (f32, f32)> =
            canvases.iter().map(|group| (group.path.as_slice(), ((group.rect.height() - group.limits.min.y).max(0.0), 0.0))).collect();
        for (row, height) in &self.open {
            for canvas in suppliers.get(row.as_slice()).into_iter().flatten() {
                if let Some((_, growth)) = budgets.get_mut(canvas) {
                    *growth += (height - sizes.strip).max(0.0);
                }
            }
        }
        // A row opens by the canvas that has the least to give it.
        let share = |row: &[bool]| {
            let budgets = suppliers.get(row).into_iter().flatten().filter_map(|canvas| budgets.get(canvas));
            budgets.map(|&(room, growth)| if growth > room { room / growth } else { 1.0 }).fold(1.0, f32::min)
        };
        let open = |path: &[bool], height: f32| self.open.get(path).map_or(height, |open| sizes.strip + (open - sizes.strip).max(0.0) * share(path));
        sizer.settled((shown, rect), &open)
    }
}

/// Whether two sizes of one split are the same, apart from rounding.
fn same_size(a: SplitSize, b: SplitSize) -> bool {
    match (a, b) {
        (SplitSize::Ratio(a), SplitSize::Ratio(b)) => (a - b).abs() < 1e-5,
        (SplitSize::FixedFirst(a), SplitSize::FixedFirst(b)) | (SplitSize::FixedSecond(a), SplitSize::FixedSecond(b)) => (a - b).abs() < 1e-2,
        _ => false,
    }
}

/// The groups of `frames`, laid out from a tree shaped as `root`, as the groups of `root`.
pub(super) fn groups_of<'a, P>(root: &'a Node<P>, frames: Frames<'_, P>) -> Frames<'a, P> {
    let own =
        |group: GroupFrame<'_, P>| Some(GroupFrame { node: node_at(root, &group.path)?, path: group.path, rect: group.rect, limits: group.limits });
    Frames { groups: frames.groups.into_iter().filter_map(own).collect(), handles: frames.handles }
}

impl<P> Sizer<'_, '_, P> {
    fn holds_stripless(&self, node: &Node<P>) -> bool {
        self.rules.stripless.is_some_and(|canvas| tree_panels(node).into_iter().any(canvas))
    }

    /// Whether `node`, in a tree that [`Shown`] made, is only minimized rows, which keep their height.
    pub(super) fn is_strip(&self, node: &Node<P>) -> bool {
        self.strips
            && match node {
                Node::Split { first, second, .. } => self.is_strip(first) && self.is_strip(second),
                Node::Tabs { minimized, .. } => *minimized,
                _ => false,
            }
    }

    /// The bounds of a group minimized to its strip: as wide as `open` and as high as the strip.
    pub(super) fn strip_bounds(&self, open: Bounds) -> Bounds {
        let mut bounds = open;
        (bounds.min.y, bounds.max.y) = (self.sizes.strip, self.sizes.strip.min(SizeLimits::BOUND));
        bounds
    }

    /// The sizes of the splits between the canvas and the rows above and below it that give each row under the canvas
    /// the height `height` says and the canvas the room they leave. A split away from the canvas keeps its size.
    fn settled(&self, root: (&Node<P>, Rect), height: &RowHeight<'_>) -> Settled {
        let mut out = Settled::default();
        self.settle(root, root.1.height(), height, &mut Vec::new(), &mut out);
        out
    }

    /// [`Self::settled`] for `node`, which holds the canvas, laid out in `rect` and to be `total` high.
    fn settle(&self, (node, rect): (&Node<P>, Rect), total: f32, height: &RowHeight<'_>, path: &mut Vec<bool>, out: &mut Settled) {
        let (Node::Split { axis, size, .. }, Some([a, b])) = (node, self.children(node, rect)) else { return };
        let canvas = [self.holds_stripless(a.0), self.holds_stripless(b.0)];
        let totals = if *axis == Axis::Y {
            let room = total - self.sizes.gap;
            let first = if canvas == [true, false] {
                path.push(true);
                let rows = self.row_heights(b, height, path, out);
                path.pop();
                (room - rows).max(0.0)
            } else {
                extent(a.1, Axis::Y)
            };
            out.push(path, *size, first, room);
            [first, (room - first).max(0.0)]
        } else {
            [total; 2]
        };
        for (second_child, child) in [(false, a), (true, b)] {
            let at = usize::from(second_child);
            if canvas[at] {
                path.push(second_child);
                self.settle(child, totals[at], height, path, out);
                path.pop();
            }
        }
    }

    /// The height of `node`, laid out in `rect` under the canvas, with each of its rows as high as `height` says.
    fn row_heights(&self, (node, rect): (&Node<P>, Rect), height: &RowHeight<'_>, path: &mut Vec<bool>, out: &mut Settled) -> f32 {
        match (node, self.children(node, rect)) {
            (Node::Split { axis: Axis::Y, size, .. }, Some([a, b])) => {
                path.push(false);
                let first = self.row_heights(a, height, path, out);
                path.pop();
                path.push(true);
                let second = self.row_heights(b, height, path, out);
                path.pop();
                out.push(path, *size, first, first + second);
                first + self.sizes.gap + second
            }
            (Node::Tabs { .. }, _) => {
                out.rows.push((path.clone(), rect.height()));
                height(path, rect.height())
            }
            _ => rect.height(),
        }
    }
}
