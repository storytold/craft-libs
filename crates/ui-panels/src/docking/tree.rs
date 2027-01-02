//! Layout to frames: where each group of a docked tree sits, how far each divider can travel and what a drag of a
//! divider writes back.
//!
//! A dragged divider grows the groups touching it on one side, up to their maximums, and shrinks the groups on the
//! other side in turn: the group touching the divider gives way down to its minimum, then the next group along the
//! axis, and so on, until every group on that side is at its minimum. Groups side by side across the axis shrink
//! together, and the line goes on past them once one is at its minimum. The line follows splits of the drag's axis
//! up the tree and ends at a split across it or beside a dock. Every other group keeps its size.
//!
//! The divider under the canvas is the top edge of the rows below it: those rows grow and shrink together, each in
//! proportion to its height and within its limits (`FrameRules::canvas`). Columns side by side under it all change by the
//! same height, each shared among the column's own rows. Rows beyond a split across the canvas's own column keep their
//! height. A divider between two rows, or between two canvases, moves as any other.
//!
//! The maths runs in reading order: a dock on `DockEdge::Start` is at the left of its rect. `frames` mirrors the
//! rects it returns for right-to-left.

use super::targets::DockSizes;
use crate::contract::SizeLimits;
use craft_behavior::dock::{Column, DockEdge, Node, SplitSize};
use craft_behavior::{Axis, Flow};
use egui::{Rect, Vec2, pos2, vec2};
use minimized::Shown;

mod minimized;

/// How far each divider beside a group that a drop makes smaller can still travel both ways: the group keeps this
/// much above its minimum, or the groups beyond it give the room.
pub const DROP_MARGIN: f32 = 1.0;

/// A group this close to a limit, in points, is at it: the difference is rounding.
const AT_LIMIT: f32 = 0.001;

type DockWidthFn<'a, P> = dyn Fn(&[Column<P>]) -> f32 + 'a;

type RailHeightsFn<'a, P> = dyn Fn(&P) -> Option<[f32; 2]> + 'a;

/// What the maths asks of the app: each panel's limits, the width of a dock's columns, the heights of its tool rails
/// and which panels have no strip.
pub struct FrameRules<'a, P> {
    limits: &'a dyn Fn(&P) -> SizeLimits,
    rail_heights: Option<&'a RailHeightsFn<'a, P>>,
    dock_width: Option<&'a DockWidthFn<'a, P>>,
    dock_claim_width: Option<&'a dyn Fn(DockEdge) -> Option<f32>>,
    stripless: Option<&'a dyn Fn(&P) -> bool>,
    canvas: Option<&'a dyn Fn(&P) -> bool>,
    dock_gap: Option<f32>,
    docks_over: bool,
}

impl<P> Clone for FrameRules<'_, P> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<P> Copy for FrameRules<'_, P> {}

impl<'a, P> FrameRules<'a, P> {
    /// Rules with the panels' `limits`. A dock is as wide as its columns' stored widths (the dock column width for
    /// a column without one) until a `dock_width` says otherwise, and every panel has a strip.
    pub fn new(limits: &'a dyn Fn(&P) -> SizeLimits) -> Self {
        FrameRules {
            limits,
            rail_heights: None,
            dock_width: None,
            dock_claim_width: None,
            stripless: None,
            canvas: None,
            dock_gap: None,
            docks_over: false,
        }
    }

    /// The least and the most height of a tool rail that is a row of the tree ([`stacked_leaves`]), its grip included:
    /// it shows no tab strip, and a row taller than its buttons would leave empty room beside the canvas. The panel
    /// keeps its `limits` for `None` or an invalid pair. Both heights must be finite and between zero and
    /// [`SizeLimits::BOUND`], inclusive, with the least no greater than the most.
    #[must_use]
    pub fn rail_heights(mut self, heights: &'a dyn Fn(&P) -> Option<[f32; 2]>) -> Self {
        self.rail_heights = Some(heights);
        self
    }

    /// The room between a dock and the node beside it, in place of the dividers' gap (`DockSizes::dock_gap`).
    #[must_use]
    pub fn dock_gap(mut self, gap: f32) -> Self {
        self.dock_gap = Some(gap);
        self
    }

    /// Docks lie over the node beside them instead of taking room from it: that node keeps the whole rect, as revealed
    /// docks do over a body-only window's canvas. Where one canvas (a [`stripless`](Self::stripless) group) has other
    /// groups beside it, they lie over it as well, between the docks, and the canvas has the whole tree's rect.
    #[must_use]
    pub fn docks_over(mut self) -> Self {
        self.docks_over = true;
        self
    }

    /// The width of a dock's columns, as dock columns are drawn.
    #[must_use]
    pub fn dock_width(mut self, width: &'a dyn Fn(&[Column<P>]) -> f32) -> Self {
        self.dock_width = Some(width);
        self
    }

    /// The width each dock reserves for the panels that are already visible before an edge reveal.
    /// A revealed dock still draws at its usual width. Use zero if the entire dock is transient;
    /// `None` keeps the ordinary layout for that side.
    #[must_use]
    pub fn dock_claim_width(mut self, claim: &'a dyn Fn(DockEdge) -> Option<f32>) -> Self {
        self.dock_claim_width = Some(claim);
        self
    }

    /// The panels that draw no strip when alone in a group.
    #[must_use]
    pub fn stripless(mut self, stripless: &'a dyn Fn(&P) -> bool) -> Self {
        self.stripless = Some(stripless);
        self
    }

    /// The panels that are the canvas the others are arranged around. The divider between the canvas and the rows
    /// under it resizes all of those rows, not only the first. Without a canvas every divider resizes the groups
    /// that touch it.
    #[must_use]
    pub fn canvas(mut self, canvas: &'a dyn Fn(&P) -> bool) -> Self {
        self.canvas = Some(canvas);
        self
    }

    /// `panels` is a canvas alone in its group.
    fn is_stripless(&self, panels: &[P]) -> bool {
        matches!(panels, [panel] if self.stripless.is_some_and(|stripless| stripless(panel)))
    }

    /// The groups under `node` outside every dock: how many are a canvas and how many are not.
    fn groups_of(&self, node: &Node<P>) -> (usize, usize) {
        match node {
            Node::Split { first, second, .. } => {
                let (a, b) = (self.groups_of(first), self.groups_of(second));
                (a.0 + b.0, a.1 + b.1)
            }
            Node::Dock { .. } => (0, 0),
            Node::Tabs { panels, .. } if self.is_stripless(panels) => (1, 0),
            _ => (0, 1),
        }
    }

    /// Whether the groups beside the canvas under `node` lie over it as the docks do: with
    /// [`docks_over`](Self::docks_over), around one canvas.
    pub fn groups_over(&self, node: &Node<P>) -> bool {
        self.docks_over && matches!(self.groups_of(node), (1, 1..))
    }

    fn dock_width_of(&self, columns: &[Column<P>], default: f32) -> f32 {
        self.dock_width.map_or_else(|| columns.iter().map(|column| column.width.unwrap_or(default)).sum(), |width| width(columns))
    }
}

/// One leaf of the tree as drawn: a tab group, an accordion or a dock.
#[derive(Debug)]
#[non_exhaustive]
pub struct GroupFrame<'a, P> {
    /// The leaf node.
    pub node: &'a Node<P>,
    /// The path to the node from the root: false is a split's first child.
    pub path: Vec<bool>,
    /// Where the leaf sits, mirrored for right-to-left.
    pub rect: Rect,
    /// What the leaf's panels allow.
    pub limits: SizeLimits,
}

impl<P> GroupFrame<'_, P> {
    /// The panel that names the group: the first of its tabs or sections. A dock has none.
    pub fn anchor(&self) -> Option<&P> {
        match self.node {
            Node::Tabs { panels, .. } => panels.first(),
            Node::Stack { entries, .. } => entries.first().map(|entry| &entry.panel),
            _ => None,
        }
    }

    /// The leaf is a dock, which dock columns draw.
    pub fn is_dock(&self) -> bool {
        matches!(self.node, Node::Dock { .. })
    }
}

/// The divider between the two children of a split that neither side owns.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SplitHandle {
    /// The path of the split from the root.
    pub path: Vec<bool>,
    /// The axis the split lays its children along.
    pub axis: Axis,
    /// The divider's rect, mirrored for right-to-left. It has no thickness when the gap is zero.
    pub divider: Rect,
    /// The rect of the whole split.
    pub split: Rect,
}

/// The frames of a tree in a rect.
#[derive(Debug)]
#[non_exhaustive]
pub struct Frames<'a, P> {
    /// The leaves, first to last.
    pub groups: Vec<GroupFrame<'a, P>>,
    /// The dividers that resize groups. A dock's boundary is the dock's own.
    pub handles: Vec<SplitHandle>,
}

impl<P> Default for Frames<'_, P> {
    fn default() -> Self {
        Frames { groups: Vec::new(), handles: Vec::new() }
    }
}

/// Whether `least` and `most` are heights a rail can take: finite, between zero and [`SizeLimits::BOUND`], in order.
pub(super) fn valid_heights([least, most]: &[f32; 2]) -> bool {
    0.0 <= *least && least <= most && *most <= SizeLimits::BOUND
}

/// The groups of `root` that hold one panel and lie above or below their neighbor in the tree, each with the whole width
/// of the split it is in. A tool rail among them may take its height from [`FrameRules::rail_heights`].
pub fn stacked_leaves<P>(root: &Node<P>) -> Vec<(&Node<P>, &P)> {
    fn walk<'n, P>(node: &'n Node<P>, stacked: bool, out: &mut Vec<(&'n Node<P>, &'n P)>) {
        match node {
            Node::Split { axis, first, second, .. } => {
                let stacked = *axis == Axis::Y;
                walk(first, stacked, out);
                walk(second, stacked, out);
            }
            Node::Tabs { panels, .. } if stacked => {
                if let [panel] = &panels[..] {
                    out.push((node, panel));
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(root, false, &mut out);
    out
}

/// Where every group of `root` sits in `rect`, and the dividers between them. A minimized row under the canvas is as
/// high as its tab strip, and the canvas has the rest of its height.
pub fn frames<'a, P: Clone>(root: &'a Node<P>, rect: Rect, sizes: &DockSizes, rules: &FrameRules<'_, P>, rtl: bool) -> Frames<'a, P> {
    let flow = Flow::new(rect, rtl);
    let mut out = match Shown::of(root, rect, sizes, rules) {
        Some(shown) => {
            let mut out = Frames::default();
            Sizer::new(&shown.root, rules, sizes).stripped().collect(&shown.root, rect, &mut Vec::new(), &mut out);
            minimized::groups_of(root, out)
        }
        None => {
            let mut out = Frames::default();
            Sizer::new(root, rules, sizes).stripped().collect(root, rect, &mut Vec::new(), &mut out);
            out
        }
    };
    if rules.groups_over(root) {
        for group in &mut out.groups {
            if matches!(group.node, Node::Tabs { panels, .. } if rules.is_stripless(panels)) {
                group.rect = rect;
            }
        }
    }
    for group in &mut out.groups {
        group.rect = flow.to_physical(group.rect);
    }
    for handle in &mut out.handles {
        handle.divider = flow.to_physical(handle.divider);
        handle.split = flow.to_physical(handle.split);
    }
    out
}

/// The sizes that move the divider of the split at `path` in `root` by `delta` points along its axis (in reading
/// order), clamped to its travel. Each is a split's path and its new size in its own mode. A minimized row keeps the
/// height it opens at.
pub fn drag_sizes<P: Clone>(
    root: &Node<P>,
    rect: Rect,
    sizes: &DockSizes,
    rules: &FrameRules<'_, P>,
    path: &[bool],
    delta: f32,
) -> Vec<(Vec<bool>, SplitSize)> {
    match Shown::of(root, rect, sizes, rules) {
        Some(shown) => shown.reopened(Sizer::new(&shown.root, rules, sizes).stripped().drag((&shown.root, rect), path, delta), rect, sizes, rules),
        None => Sizer::new(root, rules, sizes).stripped().drag((root, rect), path, delta),
    }
}

/// How far the divider of the split at `path` can move: `(lo, hi)` with `lo <= 0 <= hi`.
pub fn drag_range<P: Clone>(root: &Node<P>, rect: Rect, sizes: &DockSizes, rules: &FrameRules<'_, P>, path: &[bool]) -> (f32, f32) {
    let shown = Shown::of(root, rect, sizes, rules);
    let root = shown.as_ref().map_or(root, |shown| &shown.root);
    Sizer::new(root, rules, sizes).stripped().range((root, rect), path)
}

/// Whether every divider across `axis` along a side of the group at `group` can travel `DROP_MARGIN` both ways.
pub fn frees<P: Clone>(root: &Node<P>, rect: Rect, sizes: &DockSizes, rules: &FrameRules<'_, P>, group: Rect, axis: Axis) -> bool {
    let shown = Shown::of(root, rect, sizes, rules);
    let root = shown.as_ref().map_or(root, |shown| &shown.root);
    Sizer::new(root, rules, sizes).stripped().frees((root, rect), group, axis)
}

/// Whether the split at `root` fits both its children in `rect` at their least sizes: their least extents along its
/// axis with the divider between them, and the second child's least extent across it. A root that is no split fits.
pub fn pair_fits<P>(root: &Node<P>, rect: Rect, sizes: &DockSizes, rules: &FrameRules<'_, P>) -> bool {
    let Node::Split { axis, second, .. } = root else { return true };
    let sizer = Sizer::new(root, rules, sizes);
    let (whole, second) = (sizer.bounds(root), sizer.bounds(second));
    let across = match axis {
        Axis::X => Axis::Y,
        _ => Axis::X,
    };
    along(whole.min, *axis) <= extent(rect, *axis) && along(second.min, across) <= extent(rect, across)
}

/// Writes `sizes` (from `drag_sizes`) into the splits of `root`.
pub fn apply_sizes<P>(root: &mut Node<P>, sizes: &[(Vec<bool>, SplitSize)]) {
    for (path, size) in sizes {
        let mut node = &mut *root;
        for second_child in path {
            let Node::Split { first, second, .. } = node else { break };
            node = if *second_child { &mut **second } else { &mut **first };
        }
        if let Node::Split { size: held, .. } = node {
            *held = *size;
        }
    }
}

/// The size of a split in its own mode for a first child of `first` out of `available` points.
pub fn resized(size: SplitSize, first: f32, available: f32) -> Option<SplitSize> {
    if available <= 0.0 || !available.is_finite() || !first.is_finite() {
        return None;
    }
    let first = first.clamp(0.0, available);
    Some(match size {
        SplitSize::Ratio(_) => SplitSize::Ratio((first / available).clamp(0.0, 1.0)),
        SplitSize::FixedFirst(_) => SplitSize::FixedFirst(first),
        SplitSize::FixedSecond(_) => SplitSize::FixedSecond(available - first),
        _ => return None,
    })
}

/// The least and most size of a subtree.
#[derive(Clone, Copy)]
struct Bounds {
    min: Vec2,
    max: Vec2,
}

const OPEN_MAX: Vec2 = Vec2::new(SizeLimits::BOUND, SizeLimits::BOUND);

fn extent(rect: Rect, axis: Axis) -> f32 {
    match axis {
        Axis::X => rect.width(),
        _ => rect.height(),
    }
}

fn along(v: Vec2, axis: Axis) -> f32 {
    match axis {
        Axis::X => v.x,
        _ => v.y,
    }
}

fn is_dock<P>(node: &Node<P>) -> bool {
    matches!(node, Node::Dock { .. })
}

/// How far a group can still move toward a limit that is `distance` points away.
fn slack(distance: f32) -> f32 {
    if distance > AT_LIMIT { distance } else { 0.0 }
}

/// A split's two children as cells with the divider between them.
struct Cells {
    first: Rect,
    divider: Rect,
    second: Rect,
    first_size: f32,
    available: f32,
}

/// Divides `rect` into two cells and a divider; the first cell's size is clamped into the room.
fn split_cells(rect: Rect, axis: Axis, size: SplitSize, gap: f32) -> Option<Cells> {
    if !(rect.min.is_finite() && rect.max.is_finite() && rect.min.x <= rect.max.x && rect.min.y <= rect.max.y) || !gap.is_finite() || gap < 0.0 {
        return None;
    }
    let total = extent(rect, axis);
    let gap = gap.min(total);
    let available = total - gap;
    let space = f64::from(available);
    let wanted = match size {
        SplitSize::Ratio(ratio) => space * f64::from(ratio),
        SplitSize::FixedFirst(points) => f64::from(points),
        SplitSize::FixedSecond(points) => space - f64::from(points),
        _ => return None,
    };
    if !wanted.is_finite() {
        return None;
    }
    let first_size = wanted.clamp(0.0, space) as f32;
    let (mut first, mut divider, mut second) = (rect, rect, rect);
    match axis {
        Axis::X => {
            first.max.x = (rect.min.x + first_size).min(rect.max.x);
            divider.min.x = first.max.x;
            divider.max.x = (divider.min.x + gap).min(rect.max.x);
            second.min.x = divider.max.x;
        }
        _ => {
            first.max.y = (rect.min.y + first_size).min(rect.max.y);
            divider.min.y = first.max.y;
            divider.max.y = (divider.min.y + gap).min(rect.max.y);
            second.min.y = divider.max.y;
        }
    }
    Some(Cells { first, divider, second, first_size, available })
}

/// The range the first child's size may take in `available` points: its own and the second child's limits, scaled
/// down together when they cannot both fit.
fn split_bounds(available: f32, axis: Axis, first: Bounds, second: Bounds) -> (f32, f32) {
    let (a_min, a_max, b_min, b_max) = (along(first.min, axis), along(first.max, axis), along(second.min, axis), along(second.max, axis));
    let scale = if a_min + b_min > available { available / (a_min + b_min).max(1.0) } else { 1.0 };
    let lo = (a_min * scale).min(available);
    let hi = (available - b_min * scale).max(lo).min(available);
    let constrained_lo = lo.max(available - b_max);
    let constrained_hi = hi.min(a_max);
    if constrained_lo <= constrained_hi { (constrained_lo, constrained_hi) } else { (lo, hi) }
}

type Children<'n, P> = [(&'n Node<P>, Rect); 2];

/// Divides `room` between rows given as `(height, most)`: in proportion to their heights, and no row takes more than
/// its `most`. What a full row cannot take goes to the others.
fn shares(rows: &[(f32, f32)], room: f32) -> Vec<f32> {
    let mut taken = vec![None; rows.len()];
    let mut rest = room;
    loop {
        let open: Vec<usize> = (0..rows.len()).filter(|&at| taken[at].is_none()).collect();
        let heights: f32 = open.iter().map(|&at| rows[at].0).sum();
        let part = |at: usize| if heights > 0.0 { rest * rows[at].0 / heights } else { rest / open.len() as f32 };
        let full: Vec<usize> = open.iter().copied().filter(|&at| part(at) >= rows[at].1).collect();
        if full.is_empty() {
            return (0..rows.len()).map(|at| taken[at].unwrap_or_else(|| part(at))).collect();
        }
        for at in full {
            taken[at] = Some(rows[at].1);
            rest = (rest - rows[at].1).max(0.0);
        }
    }
}

struct Sizer<'r, 'a, P> {
    rules: &'r FrameRules<'a, P>,
    sizes: &'r DockSizes,
    /// A minimized group is as high as its strip, as in a tree that [`Shown`] made; else as high as when open.
    strips: bool,
    /// The tool rails of the tree that lie above or below their neighbor, with their least and most heights.
    rails: Vec<(&'r Node<P>, [f32; 2])>,
}

impl<'r, 'a, P> Sizer<'r, 'a, P> {
    fn new(root: &'r Node<P>, rules: &'r FrameRules<'a, P>, sizes: &'r DockSizes) -> Self {
        let rails = rules.rail_heights.map_or_else(Vec::new, |heights| {
            stacked_leaves(root)
                .into_iter()
                .filter_map(|(node, panel)| {
                    let heights = heights(panel).filter(valid_heights)?;
                    Some((node, heights))
                })
                .collect()
        });
        Sizer { rules, sizes, rails, strips: false }
    }

    /// The sizer of a tree that [`Shown`] made, where a minimized group is as high as its strip.
    fn stripped(mut self) -> Self {
        self.strips = true;
        self
    }

    /// The least and the most height of `node` where it is a tool rail that lies above or below its neighbor.
    fn rail(&self, node: &Node<P>) -> Option<[f32; 2]> {
        self.rails.iter().find(|(rail, _)| std::ptr::eq(*rail, node)).map(|(_, heights)| *heights)
    }

    fn panel(&self, panel: &P) -> Bounds {
        let limits = (self.rules.limits)(panel);
        Bounds { min: limits.min, max: limits.max.unwrap_or(OPEN_MAX) }
    }

    fn stripless(&self, panels: &[P]) -> bool {
        self.rules.is_stripless(panels)
    }

    fn dock_claim(&self, side: DockEdge) -> Option<f32> {
        self.rules.dock_claim_width.and_then(|width| width(side)).filter(|width| width.is_finite() && *width >= 0.0)
    }

    fn dock_gap(&self, claim: Option<f32>) -> f32 {
        if claim == Some(0.0) { 0.0 } else { self.rules.dock_gap.unwrap_or(self.sizes.gap) }
    }

    /// The size policy of a subtree.
    fn bounds(&self, node: &Node<P>) -> Bounds {
        let sizes = self.sizes;
        let bound = SizeLimits::BOUND;
        match node {
            Node::Dock { side, columns, .. } => {
                let claim = self.dock_claim(*side);
                let min = match claim {
                    Some(0.0) => Vec2::ZERO,
                    // A dock that keeps part of its width reserves it as its resting layout does, at least a pane.
                    Some(width) => vec2(width.clamp(sizes.least_pane, bound), sizes.least_pane),
                    None => {
                        let width = self.rules.dock_width_of(columns, sizes.column);
                        vec2(width.clamp(sizes.least_pane, bound), sizes.least_pane)
                    }
                };
                // A dock that keeps no width is not there for its split: it lifts no sibling's maximum width.
                let max = if claim == Some(0.0) { vec2(0.0, bound) } else { OPEN_MAX };
                Bounds { min, max }
            }
            // A group is as large as its largest panel allows: a panel without a maximum lifts the maximum of
            // the panels it joins.
            Node::Tabs { panels, minimized, tabs_hidden, .. } => {
                let mut min = Vec2::ZERO;
                let mut max = if panels.is_empty() { OPEN_MAX } else { Vec2::ZERO };
                for panel in panels {
                    let panel = self.panel(panel);
                    min = min.max(panel.min).max(Vec2::splat(sizes.least_pane));
                    max = max.max(panel.max);
                }
                max = max.max(min);
                if let Some([least, most]) = self.rail(node) {
                    (min.y, max.y) = (least, most);
                // A hidden strip takes no room (`Node::Tabs::tabs_hidden`): the body starts at the group's top.
                } else if !*tabs_hidden && !self.stripless(panels) {
                    min.y = (min.y + sizes.open_strip()).min(bound);
                    max.y = (max.y + sizes.open_strip()).min(bound);
                }
                let open = Bounds { min, max };
                if self.strips && *minimized { self.strip_bounds(open) } else { open }
            }
            Node::Stack { entries, .. } => {
                let mut min = Vec2::ZERO;
                let mut max = OPEN_MAX;
                if !entries.is_empty() {
                    max.x = 0.0;
                }
                for entry in entries {
                    let panel = self.panel(&entry.panel);
                    min.x = min.x.max(panel.min.x).max(sizes.least_pane);
                    min.y += if entry.open { panel.min.y.max(sizes.least_pane) + sizes.open_strip() } else { sizes.strip };
                    max.x = max.x.max(panel.max.x);
                }
                min = min.min(Vec2::splat(bound));
                Bounds { min, max: max.max(min) }
            }
            Node::Split { axis, first, second, .. } => {
                let (a, b) = (self.bounds(first), self.bounds(second));
                let gap = match (axis, &**first, &**second) {
                    (Axis::X, Node::Dock { side, .. }, _) | (Axis::X, _, Node::Dock { side, .. }) => self.dock_gap(self.dock_claim(*side)),
                    _ => sizes.gap,
                };
                let (min, max) = match axis {
                    Axis::X => (vec2(a.min.x + b.min.x + gap, a.min.y.max(b.min.y)), vec2(a.max.x + b.max.x + gap, a.max.y.min(b.max.y))),
                    _ => (vec2(a.min.x.max(b.min.x), a.min.y + b.min.y + gap), vec2(a.max.x.min(b.max.x), a.max.y + b.max.y + gap)),
                };
                Bounds { min: min.min(Vec2::splat(bound)), max: max.max(min).min(Vec2::splat(bound)) }
            }
            _ => Bounds { min: Vec2::ZERO, max: OPEN_MAX },
        }
    }

    /// The split as drawn: its stored size, clamped so both children fit their limits.
    fn split(&self, axis: Axis, size: SplitSize, first: &Node<P>, second: &Node<P>, rect: Rect) -> Option<Cells> {
        let gap = self.sizes.gap;
        let wanted = split_cells(rect, axis, size, gap)?;
        let (lo, hi) = split_bounds(wanted.available, axis, self.bounds(first), self.bounds(second));
        split_cells(rect, axis, SplitSize::FixedFirst(wanted.first_size.clamp(lo, hi)), gap)
    }

    /// The rects of a dock and of the node beside it in `rect`.
    fn dock_cells(&self, edge: DockEdge, columns: &[Column<P>], other: &Node<P>, rect: Rect) -> (Rect, Rect) {
        let claim = self.dock_claim(edge);
        let gap = self.dock_gap(claim);
        let room = (rect.width() - gap - self.bounds(other).min.x).clamp(0.0, rect.width());
        let natural = self.rules.dock_width_of(columns, self.sizes.column);
        if self.rules.docks_over {
            let width = natural.clamp(0.0, room);
            let dock = match edge {
                DockEdge::End => Rect::from_min_max(pos2(rect.right() - width, rect.top()), rect.max),
                _ => Rect::from_min_max(rect.min, pos2(rect.left() + width, rect.bottom())),
            };
            // Groups that lie over the canvas too keep their place beside the dock (`frames` gives the canvas the room).
            let rest = match edge {
                _ if !self.rules.groups_over(other) => rect,
                DockEdge::End => rect.with_max_x((dock.left() - gap).max(rect.left())),
                _ => rect.with_min_x((dock.right() + gap).min(rect.right())),
            };
            return (dock, rest);
        }
        let reserved = claim.unwrap_or(natural).clamp(0.0, room);
        let shown = claim.map_or(reserved, |_| natural.clamp(0.0, rect.width()).max(reserved));
        match edge {
            DockEdge::End => (
                Rect::from_min_max(pos2(rect.right() - shown, rect.top()), rect.max),
                Rect::from_min_max(rect.min, pos2((rect.right() - reserved - gap).max(rect.left()), rect.bottom())),
            ),
            _ => (
                Rect::from_min_max(rect.min, pos2(rect.left() + shown, rect.bottom())),
                Rect::from_min_max(pos2((rect.left() + reserved + gap).min(rect.right()), rect.top()), rect.max),
            ),
        }
    }

    /// The children of a split drawn in `rect`, with their rects.
    fn children<'n>(&self, node: &'n Node<P>, rect: Rect) -> Option<Children<'n, P>> {
        let Node::Split { axis, size, first, second, .. } = node else { return None };
        match (&**first, &**second) {
            (Node::Dock { side, columns, .. }, other) if *axis == Axis::X => {
                let (dock, rest) = self.dock_cells(*side, columns, other, rect);
                Some([(first, dock), (second, rest)])
            }
            (other, Node::Dock { side, columns, .. }) if *axis == Axis::X => {
                let (dock, rest) = self.dock_cells(*side, columns, other, rect);
                Some([(first, rest), (second, dock)])
            }
            _ => {
                let cells = self.split(*axis, *size, first, second, rect)?;
                Some([(first, cells.first), (second, cells.second)])
            }
        }
    }

    fn collect<'n>(&self, node: &'n Node<P>, rect: Rect, path: &mut Vec<bool>, out: &mut Frames<'n, P>) {
        let Some(children) = self.children(node, rect) else {
            let bounds = self.bounds(node);
            out.groups.push(GroupFrame { node, path: path.clone(), rect, limits: SizeLimits { min: bounds.min, max: Some(bounds.max) } });
            return;
        };
        if let Node::Split { axis, size, first, second, .. } = node
            && !is_dock(first)
            && !is_dock(second)
            && let Some(cells) = self.split(*axis, *size, first, second, rect)
        {
            out.handles.push(SplitHandle { path: path.clone(), axis: *axis, divider: cells.divider, split: rect });
        }
        for (second_child, (child, cell)) in children.into_iter().enumerate() {
            path.push(second_child == 1);
            self.collect(child, cell, path, out);
            path.pop();
        }
    }

    /// How far the end edge (`end`) or start edge of `node` drawn in `rect` can move along `axis`: inward until every
    /// group along the axis from that edge is at its minimum, and outward while the groups touching it stay below
    /// their maximums. Groups side by side across the axis move together, so the first of them to reach its limit
    /// stops them. A minimized row at the edge moves along with it, so the group beyond the row grows.
    fn travel(&self, node: &Node<P>, rect: Rect, axis: Axis, end: bool) -> (f32, f32) {
        let docked = matches!(node, Node::Split { first, second, .. } if is_dock(first) || is_dock(second));
        match (node, self.children(node, rect)) {
            (Node::Split { first, .. }, Some([a, b])) if docked => {
                let (other, rect) = if is_dock(first) { b } else { a };
                self.travel(other, rect, axis, end)
            }
            (Node::Split { axis: split_axis, .. }, Some([a, b])) if *split_axis == axis => {
                let (near, far) = if end { (b, a) } else { (a, b) };
                let (near_travel, far_travel) = (self.travel(near.0, near.1, axis, end), self.travel(far.0, far.1, axis, end));
                (near_travel.0 + far_travel.0, if self.is_strip(near.0) { far_travel.1 } else { near_travel.1 })
            }
            (_, Some([a, b])) => {
                let (a, b) = (self.travel(a.0, a.1, axis, end), self.travel(b.0, b.1, axis, end));
                (a.0.min(b.0), a.1.min(b.1))
            }
            (_, None) => {
                let bounds = self.bounds(node);
                let size = extent(rect, axis);
                (slack(size - along(bounds.min, axis)), slack(along(bounds.max, axis) - size))
            }
        }
    }

    /// The sizes that move the end (`end`) or start edge of `node` drawn in `rect` outward by `grow` points.
    /// Growing, only the groups touching that edge change, or those beyond the minimized rows there. Shrinking, the
    /// group at the edge gives way down to its minimum, then the next one along the axis, and so on. A `node` that does
    /// not move keeps its stored sizes, also where they are held at a limit on screen. Paths are relative to `path`.
    fn follow(&self, (node, rect): (&Node<P>, Rect), axis: Axis, end: bool, grow: f32, path: &mut Vec<bool>, out: &mut Vec<(Vec<bool>, SplitSize)>) {
        if grow == 0.0 {
            return;
        }
        let Some([a, b]) = self.children(node, rect) else { return };
        let Node::Split { axis: split_axis, size, first, second, .. } = node else { return };
        let docked = is_dock(first) || is_dock(second);
        let visit = |child: (&Node<P>, Rect), second_child: bool, grow: f32, path: &mut Vec<bool>, out: &mut Vec<(Vec<bool>, SplitSize)>| {
            path.push(second_child);
            self.follow(child, axis, end, grow, path, out);
            path.pop();
        };
        if docked {
            let dock_first = is_dock(first);
            visit(if dock_first { b } else { a }, dock_first, grow, path, out);
        } else if *split_axis == axis {
            let (near, far) = if end { (b, a) } else { (a, b) };
            let near_grow = match grow < 0.0 {
                true => grow.max(-self.travel(near.0, near.1, axis, end).0),
                false if self.is_strip(near.0) => 0.0,
                false => grow,
            };
            let far_grow = grow - near_grow;
            let (near_size, far_size) = (extent(near.1, axis) + near_grow, extent(far.1, axis) + far_grow);
            let first_size = if end { far_size } else { near_size };
            push_size(path, *size, first_size, near_size + far_size, out);
            visit(near, end, near_grow, path, out);
            if far_grow != 0.0 {
                visit(far, !end, far_grow, path, out);
            }
        } else {
            visit(a, false, grow, path, out);
            visit(b, true, grow, path, out);
        }
    }

    /// Whether the canvas touches the bottom edge of `node`.
    fn canvas_at_bottom(&self, node: &Node<P>) -> bool {
        match node {
            Node::Tabs { panels, .. } => self.rules.canvas.is_some_and(|canvas| panels.iter().any(canvas)),
            Node::Stack { entries, .. } => self.rules.canvas.is_some_and(|canvas| entries.last().is_some_and(|entry| canvas(&entry.panel))),
            Node::Split { axis: Axis::X, first, second, .. } => self.canvas_at_bottom(first) || self.canvas_at_bottom(second),
            Node::Split { second, .. } => self.canvas_at_bottom(second),
            _ => false,
        }
    }

    /// Whether a canvas is anywhere in `node`.
    fn holds_canvas(&self, node: &Node<P>) -> bool {
        let Some(canvas) = self.rules.canvas else { return false };
        match node {
            Node::Tabs { panels, .. } => panels.iter().any(canvas),
            Node::Stack { entries, .. } => entries.iter().any(|entry| canvas(&entry.panel)),
            Node::Split { first, second, .. } => self.holds_canvas(first) || self.holds_canvas(second),
            _ => false,
        }
    }

    /// The rows of `node` drawn in `rect`, top to bottom: the parts its splits of rows stack.
    fn rows<'n>(&self, node: &'n Node<P>, rect: Rect, out: &mut Vec<(&'n Node<P>, Rect)>) {
        match (node, self.children(node, rect)) {
            (Node::Split { axis: Axis::Y, .. }, Some([a, b])) => {
                self.rows(a.0, a.1, out);
                self.rows(b.0, b.1, out);
            }
            _ => out.push((node, rect)),
        }
    }

    /// The rows under the canvas that the divider above `second` resizes together, top to bottom: those of `second` and
    /// those further down the `line`. `None` when the divider is not the bottom edge of the lowest canvas.
    fn rows_under_canvas<'n>(
        &self,
        axis: Axis,
        first: &Node<P>,
        second: (&'n Node<P>, Rect),
        line: &[(usize, Children<'n, P>, bool)],
    ) -> Option<Vec<(&'n Node<P>, Rect)>> {
        if axis != Axis::Y || !self.canvas_at_bottom(first) {
            return None;
        }
        let mut rows = Vec::new();
        self.rows(second.0, second.1, &mut rows);
        for (_, [_, below], second_child) in line {
            if !second_child {
                self.rows(below.0, below.1, &mut rows);
            }
        }
        (!rows.iter().any(|(row, _)| self.holds_canvas(row))).then_some(rows)
    }

    /// How much taller `node` drawn in `rect` can get when all its rows grow together: the rows of a column add up, and
    /// of columns side by side the first that is full stops the others.
    fn growth(&self, node: &Node<P>, rect: Rect) -> f32 {
        match (node, self.children(node, rect)) {
            (Node::Split { axis: Axis::Y, .. }, Some([a, b])) => self.growth(a.0, a.1) + self.growth(b.0, b.1),
            (_, Some([a, b])) if is_dock(a.0) => self.growth(b.0, b.1),
            (_, Some([a, b])) if is_dock(b.0) => self.growth(a.0, a.1),
            (_, Some([a, b])) => self.growth(a.0, a.1).min(self.growth(b.0, b.1)),
            (_, None) => slack(self.bounds(node).max.y - rect.height()),
        }
    }

    /// What each of `rows` grows by when they grow by `grow` points together (shrink, when negative).
    fn row_grows(&self, rows: &[(&Node<P>, Rect)], grow: f32) -> Vec<f32> {
        let limits: Vec<(f32, f32)> = rows
            .iter()
            .map(|(row, rect)| {
                let room = if grow < 0.0 { self.travel(row, *rect, Axis::Y, false).0 } else { self.growth(row, *rect) };
                (rect.height(), room)
            })
            .collect();
        shares(&limits, grow.abs()).into_iter().map(|share| share.copysign(grow)).collect()
    }

    /// The sizes that grow each row of `node` drawn in `rect` by the next of `grows`, and how much `node` grows by them.
    /// Each column of a row of columns shares the row's growth among its own rows. Paths are relative to `path`.
    fn resize_rows(
        &self,
        (node, rect): (&Node<P>, Rect),
        grows: &mut dyn Iterator<Item = f32>,
        path: &mut Vec<bool>,
        out: &mut Vec<(Vec<bool>, SplitSize)>,
    ) -> f32 {
        if let (Node::Split { axis: Axis::Y, size, .. }, Some([a, b])) = (node, self.children(node, rect)) {
            path.push(false);
            let a_grow = self.resize_rows(a, grows, path, out);
            path.pop();
            path.push(true);
            let b_grow = self.resize_rows(b, grows, path, out);
            path.pop();
            if a_grow != 0.0 || b_grow != 0.0 {
                let first_size = a.1.height() + a_grow;
                push_size(path, *size, first_size, first_size + b.1.height() + b_grow, out);
            }
            return a_grow + b_grow;
        }
        let grow = grows.next().unwrap_or(0.0);
        if grow != 0.0 {
            for (second_child, column) in self.children(node, rect).into_iter().flatten().enumerate() {
                if is_dock(column.0) {
                    continue;
                }
                let mut rows = Vec::new();
                self.rows(column.0, column.1, &mut rows);
                let mut grows = self.row_grows(&rows, grow).into_iter();
                path.push(second_child == 1);
                self.resize_rows(column, &mut grows, path, out);
                path.pop();
            }
        }
        grow
    }

    /// The canvas's bottom edge, the divider of the last split of `chain` at `path`, moved by `delta` points within its
    /// range: `rows` share the room it gives or takes, and above it the canvas and the groups beyond give way in turn.
    fn drag_canvas_bottom(
        &self,
        chain: &[(&Node<P>, Rect)],
        path: &[bool],
        line: &[(usize, Children<'_, P>, bool)],
        rows: &[(&Node<P>, Rect)],
        delta: f32,
    ) -> Vec<(Vec<bool>, SplitSize)> {
        let mut out = Vec::new();
        let Some(&(node, rect)) = chain.last() else { return out };
        let (Node::Split { size, .. }, Some([first, second])) = (node, self.children(node, rect)) else { return out };
        let mut grows = self.row_grows(rows, -delta).into_iter();
        let mut path = path.to_vec();

        let above = if delta > 0.0 { delta } else { delta.max(-self.travel(first.0, first.1, Axis::Y, true).0) };
        path.push(false);
        self.follow(first, Axis::Y, true, above, &mut path, &mut out);
        path.pop();
        path.push(true);
        let below = self.resize_rows(second, &mut grows, &mut path, &mut out);
        path.pop();
        // Whether anything in the part the divider is in moved. A split whose parts both stay keeps its stored size, which
        // its limits may hold back for now.
        let mut moved = above != 0.0 || below != 0.0;
        if moved {
            let first_size = first.1.height() + above;
            push_size(&path, *size, first_size, first_size + second.1.height() + below, &mut out);
        }

        // Each split further up takes the growth of the part the divider is in, and gives its other part's share.
        let mut rest = above - delta;
        for (depth, [a, b], second_child) in line {
            path.truncate(*depth);
            path.push(!second_child);
            // What is still to be given, less the shares of the rows further up. Their sum is rounded, so a part where
            // nothing moved does not take its growth from it.
            let grown = if moved { rest - grows.as_slice().iter().sum::<f32>() } else { 0.0 };
            let (a_grow, b_grow) = if *second_child {
                let taken = rest.clamp(0.0, self.travel(a.0, a.1, Axis::Y, true).0);
                if taken > 0.0 {
                    self.follow(*a, Axis::Y, true, -taken, &mut path, &mut out);
                }
                rest -= taken;
                (-taken, grown)
            } else {
                (grown, self.resize_rows(*b, &mut grows, &mut path, &mut out))
            };
            path.pop();
            // The parts can move and still add up to no growth here, so each split looks at its own two parts.
            let resized = a_grow != 0.0 || b_grow != 0.0;
            moved |= resized;
            if resized && let Some((Node::Split { size, .. }, _)) = chain.get(*depth) {
                let first_size = a.1.height() + a_grow;
                push_size(&path, *size, first_size, first_size + b.1.height() + b_grow, &mut out);
            }
        }
        out
    }

    /// The drawn splits from `root` down to the one at `path`, each with its rect.
    fn chain<'n>(&self, root: (&'n Node<P>, Rect), path: &[bool]) -> Option<Vec<(&'n Node<P>, Rect)>> {
        let mut chain = vec![root];
        for &second in path {
            let (node, rect) = *chain.last()?;
            let [a, b] = self.children(node, rect)?;
            chain.push(if second { b } else { a });
        }
        Some(chain)
    }

    /// The ancestors that continue the line of the split at the end of `chain` along `axis`: each with its children
    /// and whether the line runs through its second child, nearest first. The line ends at a split across the axis
    /// or beside a dock.
    fn line<'n>(&self, chain: &[(&'n Node<P>, Rect)], path: &[bool], axis: Axis) -> Vec<(usize, Children<'n, P>, bool)> {
        let mut line = Vec::new();
        for depth in (0..path.len()).rev() {
            let Some(&(node, rect)) = chain.get(depth) else { break };
            let Node::Split { axis: split_axis, first, second, .. } = node else { break };
            if *split_axis != axis || is_dock(first) || is_dock(second) {
                break;
            }
            let (Some(children), Some(&second_child)) = (self.children(node, rect), path.get(depth)) else { break };
            line.push((depth, children, second_child));
        }
        line
    }

    /// The divider of the split at `path` under `root` moved by `delta` points, clamped to its travel. The groups
    /// touching the divider on the side it moves toward give way, then the groups beyond them along the axis, one
    /// after another, as far as the line of same-axis splits reaches; the groups on the other side that touch the
    /// divider take the room, or the ones beyond a minimized row that touches it. Paths are absolute, like `path`.
    fn drag(&self, root: (&Node<P>, Rect), path: &[bool], delta: f32) -> Vec<(Vec<bool>, SplitSize)> {
        let Some(chain) = self.chain(root, path) else { return Vec::new() };
        let Some(&(node, rect)) = chain.last() else { return Vec::new() };
        let Node::Split { axis, size, first, second, .. } = node else { return Vec::new() };
        let axis = *axis;
        let Some(cells) = self.split(axis, *size, first, second, rect) else { return Vec::new() };
        let (lo, hi) = self.range(root, path);
        let delta = delta.clamp(lo, hi);
        if delta == 0.0 || !delta.is_finite() || cells.available <= 0.0 {
            return Vec::new();
        }
        let line = self.line(&chain, path, axis);
        if let Some(rows) = self.rows_under_canvas(axis, first, (second, cells.second), &line) {
            return self.drag_canvas_bottom(&chain, path, &line, &rows, delta);
        }
        // Toward the end edge the second child gives way, toward the start the first.
        let forward = delta > 0.0;
        let moved = delta.abs();
        let given = if forward {
            moved.min(self.travel(second, cells.second, axis, false).0)
        } else {
            moved.min(self.travel(first, cells.first, axis, true).0)
        };
        // A minimized row behind the divider only moves along: the group beyond it takes the room.
        let mut owed = if self.is_strip(if forward { first } else { second }) { moved } else { 0.0 };
        let (first_grow, second_grow) = if forward { (moved - owed, -given) } else { (-given, moved - owed) };
        let mut out = Vec::new();
        let mut path = path.to_vec();
        if first_grow != 0.0 || second_grow != 0.0 {
            let first_size = cells.first_size + first_grow;
            push_size(&path, *size, first_size, first_size + extent(cells.second, axis) + second_grow, &mut out);
        }
        path.push(false);
        self.follow((first, cells.first), axis, true, first_grow, &mut path, &mut out);
        path.pop();
        path.push(true);
        self.follow((second, cells.second), axis, false, second_grow, &mut path, &mut out);
        path.pop();
        // What the split's own child could not give, the ancestors' children beyond it give: the split grows by
        // `rest` toward them, and so does each ancestor until one absorbs it. On the other side it shrinks by `owed`.
        let mut rest = moved - given;
        for (depth, [a, b], second_child) in line {
            if rest <= 0.0 && owed <= 0.0 {
                break;
            }
            path.truncate(depth);
            let (a_size, b_size) = (extent(a.1, axis), extent(b.1, axis));
            let grown = rest - owed;
            let (first_size, second_size) = match (forward, second_child) {
                (true, false) => {
                    let taken = rest.min(self.travel(b.0, b.1, axis, false).0);
                    path.push(true);
                    self.follow(b, axis, false, -taken, &mut path, &mut out);
                    path.pop();
                    let sizes = (a_size + grown, b_size - taken);
                    rest -= taken;
                    sizes
                }
                (false, true) => {
                    let taken = rest.min(self.travel(a.0, a.1, axis, true).0);
                    path.push(false);
                    self.follow(a, axis, true, -taken, &mut path, &mut out);
                    path.pop();
                    let sizes = (a_size - taken, b_size + grown);
                    rest -= taken;
                    sizes
                }
                (true, true) => {
                    let taken = if self.is_strip(a.0) { 0.0 } else { owed };
                    path.push(false);
                    self.follow(a, axis, true, taken, &mut path, &mut out);
                    path.pop();
                    owed -= taken;
                    (a_size + taken, b_size + grown)
                }
                (false, false) => {
                    let taken = if self.is_strip(b.0) { 0.0 } else { owed };
                    path.push(true);
                    self.follow(b, axis, false, taken, &mut path, &mut out);
                    path.pop();
                    owed -= taken;
                    (a_size + grown, b_size + taken)
                }
            };
            if (first_size, second_size) != (a_size, b_size)
                && let Some((Node::Split { size, .. }, _)) = chain.get(depth)
            {
                push_size(&path, *size, first_size, first_size + second_size, &mut out);
            }
        }
        out
    }

    /// How far the divider of the split at `path` under `root` can move: `(lo, hi)`, with `lo <= 0 <= hi`. Each way
    /// it is the lesser of the room the groups touching the divider (or beyond a minimized row there) have to grow and
    /// the room every group beyond the divider, along the line of same-axis splits, has to shrink. The rows under the
    /// canvas grow together, so there it is the room all of them have.
    fn range(&self, root: (&Node<P>, Rect), path: &[bool]) -> (f32, f32) {
        let Some(chain) = self.chain(root, path) else { return (0.0, 0.0) };
        let Some(&(node, rect)) = chain.last() else { return (0.0, 0.0) };
        let Node::Split { axis, size, first, second, .. } = node else { return (0.0, 0.0) };
        let Some(cells) = self.split(*axis, *size, first, second, rect) else { return (0.0, 0.0) };
        let (mut first_in, mut first_out) = self.travel(first, cells.first, *axis, true);
        let (mut second_in, mut second_out) = self.travel(second, cells.second, *axis, false);
        let (mut first_strip, mut second_strip) = (self.is_strip(first), self.is_strip(second));
        let line = self.line(&chain, path, *axis);
        if let Some(rows) = self.rows_under_canvas(*axis, first, (second, cells.second), &line) {
            second_out = rows.iter().map(|(row, rect)| self.growth(row, *rect)).sum();
            // A minimized row among them has no growth, so no row beyond it stands in for the room.
            second_strip = false;
        }
        for (_, [a, b], second_child) in line {
            if second_child {
                let (inward, outward) = self.travel(a.0, a.1, *axis, true);
                first_in += inward;
                if first_strip {
                    (first_out, first_strip) = (outward, self.is_strip(a.0));
                }
            } else {
                let (inward, outward) = self.travel(b.0, b.1, *axis, false);
                second_in += inward;
                if second_strip {
                    (second_out, second_strip) = (outward, self.is_strip(b.0));
                }
            }
        }
        (-first_in.min(second_out), first_out.min(second_in))
    }

    /// Whether every divider of `root` across `axis` that runs along a side of the group drawn at `group` can travel
    /// `DROP_MARGIN` both ways: a group at its minimum holds no divider still while the groups beyond it can give way.
    fn frees(&self, root: (&Node<P>, Rect), group: Rect, axis: Axis) -> bool {
        let edges = |rect: Rect| match axis {
            Axis::X => (rect.left(), rect.right()),
            _ => (rect.top(), rect.bottom()),
        };
        let (start, end) = edges(group);
        let beside = |child: Rect, edge: f32, own: f32| child.contains(group.center()) && (edge - own).abs() < 0.5;
        let mut nodes = vec![(root.0, root.1, Vec::new())];
        while let Some((node, rect, path)) = nodes.pop() {
            let (Node::Split { axis: split_axis, .. }, Some([a, b])) = (node, self.children(node, rect)) else { continue };
            if *split_axis == axis && (beside(a.1, edges(a.1).1, end) || beside(b.1, edges(b.1).0, start)) {
                let (lo, hi) = self.range(root, &path);
                if -lo < DROP_MARGIN || hi < DROP_MARGIN {
                    return false;
                }
            }
            for (second, (child, rect)) in [(false, a), (true, b)] {
                let mut path = path.clone();
                path.push(second);
                nodes.push((child, rect, path));
            }
        }
        true
    }
}

/// The size of a split at `path` whose first child is `first` of `available` points, in the split's own mode `size`:
/// a fixed side keeps its points, a ratio stays a ratio.
fn push_size(path: &[bool], size: SplitSize, first: f32, available: f32, out: &mut Vec<(Vec<bool>, SplitSize)>) {
    if let Some(size) = resized(size, first, available) {
        out.push((path.to_vec(), size));
    }
}
