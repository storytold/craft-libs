//! The rows below the canvas: a closed row gives its height to the canvas, and takes it back when it reopens.
//!
//! A split holds shares or lengths of its own room, so what a row is high follows from the area's height and the
//! panels' limits. Only the renderer knows both: it notes the heights it drew on the workspace
//! ([`Workspace::note_row_heights`](super::Workspace::note_row_heights)), a minimized row at the height it opens at
//! rather than its strip's. An edit before the next drawing moves the note
//! along by the new splits. Without a note a close or reopen changes no
//! split, and the neighbour in the split takes or gives the room.

use std::sync::{Arc, Mutex, PoisonError};

use crate::flow::Axis;

use super::{edit::tree_panels, node::Node, split::SplitSize};

/// The heights the renderer last drew the rows at, with the dock area that drew them; an edit's own heights have no
/// area. The clones of a workspace share the note; an edit gives the edited workspace a note of its own.
#[derive(Clone, Debug)]
pub(super) struct RowNote<P>(Arc<Mutex<Vec<Noted<P>>>>);

#[derive(Clone, Debug)]
struct Noted<P> {
    /// The dock area that drew the heights.
    by: Option<u64>,
    /// The viewport and its frame that last showed the area.
    shown: Option<(u64, u64)>,
    heights: RowHeights<P>,
}

impl<P> Noted<P> {
    /// The area's note on an edited workspace, with its heights there. An area that draws after the edit in the same frame
    /// notes that on the workspace before the edit, so it counts as shown for a frame more.
    fn edited(&self, heights: RowHeights<P>) -> Self {
        Self { by: self.by, shown: self.shown.map(|(viewport, frame)| (viewport, frame.saturating_add(1))), heights }
    }
}

impl<P> Default for RowNote<P> {
    fn default() -> Self {
        Self::new(None)
    }
}

impl<P> RowNote<P> {
    pub(super) fn new(heights: Option<RowHeights<P>>) -> Self {
        Self(Arc::new(Mutex::new(heights.into_iter().map(|heights| Noted { by: None, shown: None, heights }).collect())))
    }

    pub(super) fn set(&self, area: u64, heights: RowHeights<P>) {
        let mut noted = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let shown = noted.iter().find(|note| note.by == Some(area)).and_then(|note| note.shown);
        noted.retain(|note| note.by.is_some_and(|by| by != area));
        noted.push(Noted { by: Some(area), shown, heights });
    }

    /// `area` shows in the frame `frame` of `viewport`; `now` gives the frame number of a viewport, `None` for a
    /// closed one. The heights of an area go when its viewport closed or ran a frame since without it: that area is gone,
    /// so it leaves the heights to the ones that remain.
    pub(super) fn shown(&self, area: u64, viewport: u64, frame: u64, now: impl Fn(u64) -> Option<u64>) {
        let mut noted = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(own) = noted.iter_mut().find(|note| note.by == Some(area)) {
            own.shown = Some((viewport, frame));
        }
        noted.retain(|note| {
            note.shown.is_none_or(|(at, last)| {
                let now = if at == viewport { Some(frame) } else { now(at) };
                now.is_some_and(|now| last.saturating_add(1) >= now)
            })
        });
    }
}

impl<P: Clone> RowNote<P> {
    /// The heights drawn; `None` when several dock areas drew the workspace, since an edit does not say whose it is.
    pub(super) fn get(&self) -> Option<RowHeights<P>> {
        match &self.0.lock().unwrap_or_else(PoisonError::into_inner)[..] {
            [note] => Some(note.heights.clone()),
            _ => None,
        }
    }

    /// Whether several dock areas drew the workspace. An edit keeps that: the areas still show it, and one of them
    /// drawing first is no sole author.
    pub(super) fn contested(&self) -> bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).len() > 1
    }
}

impl<P: Clone + PartialEq> RowNote<P> {
    /// The note of several areas after an edit changed the splits to those of `root`: the areas still show the
    /// workspace, each at heights of its own, so the first to draw again is no sole author.
    pub(super) fn redrawn(&self, root: Option<&Node<P>>) -> Self {
        let noted = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let redrawn = noted.iter().map(|note| note.edited(root.map_or_else(|| note.heights.clone(), |root| note.heights.redrawn(root))));
        Self(Arc::new(Mutex::new(redrawn.collect())))
    }

    /// The note with the panel `from` named `to`: the heights of every area, each still with its area.
    pub(super) fn renamed(&self, from: &P, to: &P) -> Self {
        let noted = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match &noted[..] {
            [note] => Self::new(Some(note.heights.clone().renamed(from, to))),
            all => {
                let renamed = all.iter().map(|note| note.edited(note.heights.clone().renamed(from, to)));
                Self(Arc::new(Mutex::new(renamed.collect())))
            }
        }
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
    /// The least and the most height the renderer draws each panel's group at.
    pub(super) limits: Vec<(P, [f32; 2])>,
}

/// A row below the canvas that comes back with a hidden panel: its height, and the rows that grew into its room
/// ([`Location::grown`](super::Location::grown)).
#[derive(Clone, Debug)]
pub(super) struct ReopenedRow<P> {
    pub(super) panel: P,
    pub(super) height: f32,
    pub(super) grown: Vec<(P, f32)>,
}

fn holds<P>(node: &Node<P>, test: &dyn Fn(&P) -> bool) -> bool {
    tree_panels(node).into_iter().any(test)
}

/// The group of `panel` when it is a row below the canvas, with nothing beside it, under the panel `canvas` names.
fn row_of<'n, P: PartialEq>(root: &'n Node<P>, panel: &P, canvas: &dyn Fn(&P) -> bool) -> Option<&'n Node<P>> {
    let mut node = root;
    let mut below = false;
    while let Node::Split { axis, first, second, .. } = node {
        let lower = holds(second, &|p| p == panel);
        let (own, other) = if lower { (second, first) } else { (first, second) };
        if below {
            if *axis != Axis::Y {
                return None;
            }
        } else if !holds(own, canvas) {
            if !lower || *axis != Axis::Y || !holds(other, canvas) {
                return None;
            }
            below = true;
        }
        node = own;
    }
    (below && holds(node, &|p| p == panel)).then_some(node)
}

/// The panels of the rows below the canvas in `node`.
fn panels_below<'n, P>(node: &'n Node<P>, canvas: &dyn Fn(&P) -> bool, out: &mut Vec<&'n P>) {
    let Node::Split { axis, first, second, .. } = node else { return };
    let sides = (holds(first, canvas), holds(second, canvas));
    if *axis == Axis::Y && sides == (true, false) {
        out.extend(tree_panels(second));
    }
    if sides.0 && (*axis != Axis::Y || !sides.1) {
        panels_below(first, canvas, out);
    }
    if sides.1 && (*axis != Axis::Y || !sides.0) {
        panels_below(second, canvas, out);
    }
}

/// Whether two trees give the same groups the same shares: they differ at most in the tabs shown and their order.
pub(super) fn same_rooms<P: PartialEq>(a: &Node<P>, b: &Node<P>) -> bool {
    match (a, b) {
        (Node::Split { axis, size, first, second }, Node::Split { axis: other_axis, size: other_size, first: other_first, second: other_second }) => {
            axis == other_axis && size == other_size && same_rooms(first, other_first) && same_rooms(second, other_second)
        }
        (Node::Split { .. }, _) | (_, Node::Split { .. }) => false,
        (Node::Tabs { panels, .. }, Node::Tabs { panels: other, .. }) => {
            panels.len() == other.len() && panels.iter().all(|panel| other.contains(panel))
        }
        _ => tree_panels(a) == tree_panels(b),
    }
}

/// Whether two docked trees give the same groups the same shares ([`same_rooms`]), or neither has a tree.
pub(super) fn same_roots<P: PartialEq>(a: Option<&Node<P>>, b: Option<&Node<P>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same_rooms(a, b),
        (None, None) => true,
        _ => false,
    }
}

impl<P: Clone + PartialEq> RowHeights<P> {
    fn group(&self, panel: &P) -> Option<f32> {
        self.groups.iter().find(|(p, _)| p == panel).map(|(_, height)| *height)
    }

    /// The height of the row below the canvas that closing the panels `closed` together takes away; `None` when they are
    /// not the whole of one.
    pub(super) fn closed_row(&self, root: &Node<P>, closed: &[P], canvas: &dyn Fn(&P) -> bool) -> Option<f32> {
        let panel = closed.first()?;
        let row = row_of(root, panel, canvas)?;
        tree_panels(row).into_iter().all(|p| closed.contains(p)).then(|| self.group(panel))?
    }

    /// The rows below the canvas that an edit from `root` to `next` made higher, each with the share of its new height it
    /// had before.
    pub(super) fn grown(&self, root: &Node<P>, next: &Node<P>, canvas: &dyn Fn(&P) -> bool) -> Vec<(P, f32)> {
        // Both by their splits: the drawn heights also follow limits the new ones do not know.
        let (old, new) = (self.redrawn(root), self.redrawn(next));
        let share = |(panel, height): &(P, f32)| {
            let before = old.group(panel).filter(|before| *before < *height)?;
            row_of(next, panel, canvas).map(|_| (panel.clone(), before / *height))
        };
        new.groups.iter().filter_map(share).collect()
    }

    /// Notes `height` for the row of `panel` below the canvas, which an edit brought back into `root`. False when
    /// `panel` joined a group that `was_shown`, which has its height, or is in no such row.
    pub(super) fn reopen_row(&mut self, root: &Node<P>, panel: &P, height: f32, canvas: &dyn Fn(&P) -> bool, was_shown: impl Fn(&P) -> bool) -> bool {
        let Some(row) = row_of(root, panel, canvas) else { return false };
        let panels = tree_panels(row);
        if panels.iter().any(|p| was_shown(p)) {
            return false;
        }
        for panel in panels {
            self.set(panel.clone(), height);
        }
        true
    }

    /// Notes the rows `grown` that `root` shows below the canvas at their shares of their heights.
    pub(super) fn give_back(&mut self, root: &Node<P>, grown: &[(P, f32)], canvas: &dyn Fn(&P) -> bool) {
        let drawn = self.clone();
        for (panel, share) in grown {
            if let (Some(row), Some(height)) = (row_of(root, panel, canvas), drawn.group(panel)) {
                for panel in tree_panels(row) {
                    self.set(panel.clone(), height * share);
                }
            }
        }
    }

    fn set(&mut self, panel: P, height: f32) {
        self.groups.retain(|(p, _)| *p != panel);
        self.groups.push((panel, height));
    }

    /// These heights with the panel `from` named `to`.
    pub(super) fn renamed(mut self, from: &P, to: &P) -> Self {
        let names = self.groups.iter_mut().map(|(panel, _)| panel).chain(self.limits.iter_mut().map(|(panel, _)| panel));
        names.filter(|panel| *panel == from).for_each(|panel| *panel = to.clone());
        self
    }

    /// The heights `root` is drawn at by its splits and the groups' limits, for an edit no renderer has drawn yet.
    pub(super) fn redrawn(&self, root: &Node<P>) -> Self {
        let mut next = Self { groups: Vec::new(), ..self.clone() };
        self.draw(root, self.area, &mut next.groups);
        next
    }

    fn draw(&self, node: &Node<P>, height: f32, out: &mut Vec<(P, f32)>) {
        match node {
            Node::Split { axis: Axis::Y, size, first, second } => {
                let available = (height - self.gap).max(0.0);
                let wanted = match *size {
                    SplitSize::Ratio(ratio) => available * ratio,
                    SplitSize::FixedFirst(length) => length,
                    SplitSize::FixedSecond(length) => available - length,
                };
                let ([top, top_most], [bottom, bottom_most]) = (self.bounds(first), self.bounds(second));
                // Least heights that do not fit together shrink alike.
                let scale = if top + bottom > available { available / (top + bottom).max(1.0) } else { 1.0 };
                let low = (top * scale).min(available);
                let high = (available - bottom * scale).max(low).min(available);
                // The most heights count while both sides can keep to them, as the renderer has it.
                let (most_low, most_high) = (low.max(available - bottom_most), high.min(top_most));
                let (low, high) = if most_low <= most_high { (most_low, most_high) } else { (low, high) };
                let upper = wanted.min(high).max(low);
                self.draw(first, upper, out);
                self.draw(second, available - upper, out);
            }
            Node::Split { first, second, .. } => {
                self.draw(first, height, out);
                self.draw(second, height, out);
            }
            Node::Dock { .. } => {}
            leaf => out.extend(tree_panels(leaf).into_iter().map(|panel| (panel.clone(), height))),
        }
    }

    /// The least and the most height of `node`.
    fn bounds(&self, node: &Node<P>) -> [f32; 2] {
        const OPEN: [f32; 2] = [0.0, f32::INFINITY];
        match node {
            Node::Split { axis, first, second, .. } => {
                let ([a, a_most], [b, b_most]) = (self.bounds(first), self.bounds(second));
                let (least, most) = match axis {
                    Axis::Y => (a + self.gap + b, a_most + self.gap + b_most),
                    _ => (a.max(b), a_most.min(b_most)),
                };
                [least, most.max(least)]
            }
            Node::Dock { .. } => OPEN,
            leaf => {
                let limits = |panel: &P| self.limits.iter().find(|(p, _)| p == panel).map_or(OPEN, |(_, limits)| *limits);
                let larger = |a: [f32; 2], b: [f32; 2]| [a[0].max(b[0]), a[1].max(b[1])];
                tree_panels(leaf).into_iter().map(limits).reduce(larger).unwrap_or(OPEN)
            }
        }
    }

    fn least(&self, node: &Node<P>) -> f32 {
        self.bounds(node)[0]
    }

    /// The height `node`, which holds the canvas, needs for its rows at their noted heights and the canvas at its least
    /// height.
    fn needed(&self, node: &Node<P>, canvas: &dyn Fn(&P) -> bool) -> Option<f32> {
        let Node::Split { axis, first, second, .. } = node else { return Some(self.least(node)) };
        let (own, other) = match (holds(first, canvas), holds(second, canvas)) {
            (true, false) => (first, second),
            (false, true) => (second, first),
            (true, true) if *axis != Axis::Y => {
                return Some(self.needed(first, canvas)?.max(self.needed(second, canvas)?));
            }
            _ => return Some(self.least(node)),
        };
        let own = self.needed(own, canvas)?;
        if *axis == Axis::Y { Some(own + self.gap + self.extent(other)?) } else { Some(own) }
    }

    /// These heights with every group below the canvas of `root` at `share` of its own.
    fn lowered(&self, root: &Node<P>, share: f32, canvas: &dyn Fn(&P) -> bool) -> Self {
        let mut below = Vec::new();
        panels_below(root, canvas, &mut below);
        let mut lowered = self.clone();
        lowered.groups.iter_mut().filter(|(panel, _)| below.contains(&panel)).for_each(|(_, height)| *height *= share);
        lowered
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
    /// Rows that leave the canvas less than its least height give way below it, all by the same share; the rows above
    /// the canvas keep their heights.
    /// `None` when a row has no note, or the area has no room for rows below the canvas.
    pub(super) fn settled(&self, root: &Node<P>, canvas: &dyn Fn(&P) -> bool) -> Option<Node<P>> {
        let (full, bare) = (self.needed(root, canvas)?, self.lowered(root, 0.0, canvas).needed(root, canvas)?);
        let mut settled = root.clone();
        if full <= self.area {
            self.settle(&mut settled, self.area, canvas)?;
        } else if bare < self.area {
            self.lowered(root, (self.area - bare) / (full - bare), canvas).settle(&mut settled, self.area, canvas)?;
        } else {
            return None;
        }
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
