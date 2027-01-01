//! Where a drop puts the panels it moves: the layout after the drop, pruned as the dock area shows it and laid out by
//! the functions the dock draws with, so a drop's mark is the rect the moved panels take once dropped.

use super::frame::{maximize, split_below};
use super::tree::{self, FrameRules};
use super::{ColumnBar, DockSizes, HidePanels, PanelSpec, column_cells, column_scrolls, group_rects, stacked_height};
use craft_behavior::Flow;
use craft_behavior::dock::{Column, Layout, Node, SplitSize, node_at, tree_panels};
use egui::Rect;
use std::hash::Hash;

/// How a dock lays out its panels, which its drop target reads to mark where a drop puts them
/// (`DockDropTarget::placing`).
#[non_exhaustive]
pub struct Placing<'a, P> {
    /// The dock's sizes.
    pub sizes: DockSizes,
    /// Each panel's spec: its limits, heights and whether it is a canvas.
    pub spec: &'a dyn Fn(&P) -> PanelSpec,
    /// The panels that always show, such as a canvas.
    pub protected: &'a dyn Fn(&P) -> bool,
    /// The panels the area hides, as the shell's visibility leaves them.
    pub hide: HidePanels<'a>,
    /// The panel whose frame the area shows maximized.
    pub maximized: Option<&'a P>,
    /// The floating window whose column the dock lays out, by its id; `None` for a dock area's docked tree.
    pub window: Option<u64>,
}

impl<'a, P> Placing<'a, P> {
    /// The placing of a dock area's docked tree that hides nothing.
    pub fn new(sizes: DockSizes, spec: &'a dyn Fn(&P) -> PanelSpec, protected: &'a dyn Fn(&P) -> bool) -> Self {
        Placing { sizes, spec, protected, hide: HidePanels::None, maximized: None, window: None }
    }

    /// The area hides `hide` and shows the frame of `maximized` alone.
    #[must_use]
    pub fn shown(mut self, hide: HidePanels<'a>, maximized: Option<&'a P>) -> Self {
        self.hide = hide;
        self.maximized = maximized;
        self
    }

    /// The placing of the floating window `window` instead of the docked tree.
    #[must_use]
    pub fn window(mut self, window: u64) -> Self {
        self.window = Some(window);
        self
    }
}

/// Runs `f` with the rules a dock area lays its docked tree out by: each panel's limits from `spec`, a dock as wide as
/// its columns' natural widths ([`DockSizes::natural`]) and [`DockSizes::dock_gap`] from the node beside it, and no
/// strip on a canvas alone in its group.
pub fn with_area_rules<P, R>(sizes: &DockSizes, spec: &dyn Fn(&P) -> PanelSpec, f: impl FnOnce(FrameRules<'_, P>) -> R) -> R {
    let limits = |panel: &P| spec(panel).limits;
    let dock_width = |columns: &[Column<P>]| sizes.natural(columns, spec).iter().map(|(width, _)| *width).sum::<f32>();
    let canvas = |panel: &P| spec(panel).canvas;
    let rail_heights = |panel: &P| spec(panel).rail_heights(sizes);
    f(FrameRules::new(&limits).rail_heights(&rail_heights).dock_width(&dock_width).stripless(&canvas).canvas(&canvas).dock_gap(sizes.dock_gap))
}

/// The rect the panels `moved` take in `layout`, the layout after a drop, laid out in `room` (the room the dock
/// registered, `DockTargets::room`) as the dock lays it out, pruned as the area shows it: the union of the rects of the
/// groups that hold them, or the cell of a dock column they make up alone. `None` where one of them lands where the
/// layout gives it no rect of its own: hidden, in a collapsed column (icons), in a stepped column (sized by its
/// content as it shows) or in a group of a column whose groups are taller than it (placed by its scroll).
pub fn placed_rect<P: Clone + Eq + Hash>(layout: &Layout<P>, moved: &[P], room: Rect, placing: &Placing<'_, P>, rtl: bool) -> Option<Rect> {
    let view = maximize(layout, placing.maximized, placing.hide, placing.protected);
    let layout: &Layout<P> = &view.layout;
    let mut rects = Vec::new();
    match placing.window {
        Some(id) => {
            let window = layout.floating.iter().find(|window| window.id == id)?;
            column_rects(&window.column, room, ColumnBar::Window, false, placing, moved, &mut rects)?;
        }
        None => {
            let root = layout.root.as_ref()?;
            let flow = Flow::new(room, rtl);
            with_area_rules(&placing.sizes, placing.spec, |rules| {
                for frame in tree::frames(root, room, &placing.sizes, &rules, rtl).groups {
                    match frame.node {
                        Node::Dock { side, columns, .. } => {
                            for (at, (column, cell)) in
                                columns.iter().zip(column_cells(columns, frame.rect, *side, flow, &placing.sizes, placing.spec)).enumerate()
                            {
                                let card = placing.sizes.card_place(at, column, placing.spec).is_some();
                                column_rects(column, cell, ColumnBar::Own, card, placing, moved, &mut rects)?;
                            }
                        }
                        Node::Tabs { panels, .. } if panels.iter().any(|panel| moved.contains(panel)) => rects.push(frame.rect),
                        Node::Stack { entries, .. } if entries.iter().any(|entry| moved.contains(&entry.panel)) => rects.push(frame.rect),
                        _ => {}
                    }
                }
                Some(())
            })?;
        }
    }
    rects.into_iter().reduce(Rect::union)
}

/// The room a dock laid its panels out in and how it lays them out: what [`split_keeping_row_below`] measures with.
pub(super) struct Laid<'a, P> {
    pub room: Rect,
    pub placing: &'a Placing<'a, P>,
    pub rtl: bool,
}

// A derive would ask for a panel type that copies.
impl<P> Clone for Laid<'_, P> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<P> Copy for Laid<'_, P> {}

/// The size of the split between the frame of `canvas` and the rows under it in `rest`, `layout` without the panels a
/// drop moves, with which those rows together stay as high as `layout` shows them: what the moved panels leave goes to
/// the canvas's side. The split keeps its own unit, and its own size where no frame closes, no height changes or
/// nothing is laid out: a tab that leaves its group may have held the group higher than its size, which ends with it.
/// `None` without a row under the canvas.
pub(super) fn split_keeping_row_below<P: Clone + Eq + Hash>(
    layout: &Layout<P>,
    rest: &Layout<P>,
    canvas: &P,
    laid: Option<Laid<'_, P>>,
) -> Option<SplitSize> {
    let split = split_below(rest, canvas)?;
    let root = rest.root.as_ref()?;
    let Some(Node::Split { first, second, .. }) = node_at(root, &split.path) else { return None };
    if layout.root.as_ref().is_some_and(|before| frame_count(before) == frame_count(root)) {
        return Some(split.size);
    }
    let sized = laid.and_then(|Laid { room, placing, rtl }| {
        let height = |layout: &Layout<P>, node: &Node<P>| {
            let panels: Vec<P> = tree_panels(node).into_iter().cloned().collect();
            placed_rect(layout, &panels, room, placing, rtl).map(|rect| rect.height())
        };
        let (kept, above, grown) = (height(layout, second)?, height(rest, first)?, height(rest, second)?);
        let available = above + grown;
        if (grown - kept).abs() < 0.5 { None } else { tree::resized(split.size, available - kept, available) }
    });
    Some(sized.unwrap_or(split.size))
}

fn frame_count<P>(node: &Node<P>) -> usize {
    match node {
        Node::Split { first, second, .. } => frame_count(first) + frame_count(second),
        _ => 1,
    }
}

/// Adds the rects the moved panels take in `column` at `cell` to `rects`: the cell when they make up the column, else
/// the rects of its groups that hold them. `None` when one lands in a collapsed or stepped column, or in a group of a
/// column whose groups scroll.
fn column_rects<P: PartialEq>(
    column: &Column<P>,
    cell: Rect,
    bar: ColumnBar,
    card: bool,
    placing: &Placing<'_, P>,
    moved: &[P],
    rects: &mut Vec<Rect>,
) -> Option<()> {
    let moves = |panel: &P| moved.contains(panel);
    if !column.panels().any(moves) {
        return Some(());
    }
    if column.iconic || placing.sizes.stepped(column, placing.spec).is_some() {
        return None;
    }
    if column.panels().all(moves) {
        rects.push(cell);
        return Some(());
    }
    // A column whose groups are taller than it scrolls them, so where they show depends on its scroll.
    let insets = if card { 2.0 * placing.sizes.card } else { 0.0 };
    if column_scrolls(stacked_height(column, placing.spec, &placing.sizes) + bar.height(&placing.sizes) + insets, cell.height()) {
        return None;
    }
    let groups = column.groups.iter().zip(group_rects(column, placing.spec, cell, bar, &placing.sizes));
    rects.extend(groups.filter(|(group, _)| group.panels.iter().any(moves)).map(|(_, rect)| rect));
    Some(())
}
