//! What the tree adds around the groups: Maximize Frame, the hidden-panel prune and the outer edge bands.

use super::config::DockConfig;
use super::event::HidePanels;
use super::targets::{DockSizes, DockSpot, DockTargets};
use super::tree;
use craft_behavior::dock::{Column, Floating, Group, Layout, Node, PanelPlace, SplitSize, node_at, tree_panels};
use craft_behavior::{Axis, DockSide};
use egui::{Context, Id, Pos2, Rect, Vec2};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Debug;
use std::hash::Hash;

/// A layout as it is shown: a maximized frame alone, hidden panels left out.
#[derive(Debug)]
#[non_exhaustive]
pub struct FrameView<'a, P: Clone> {
    /// The layout to draw.
    pub layout: Cow<'a, Layout<P>>,
    /// The panel whose frame is maximized.
    pub maximized: Option<P>,
    /// The panels the view leaves out.
    pub hidden: Vec<P>,
    /// The layout path of each split of the view, by the split's view path; `None` when the view is the layout.
    pub paths: Option<HashMap<Vec<bool>, Vec<bool>>>,
}

impl<P: Clone> FrameView<'_, P> {
    /// The view with its layout owned, to keep it past the layout it was made from.
    pub fn into_owned(self) -> FrameView<'static, P> {
        FrameView { layout: Cow::Owned(self.layout.into_owned()), maximized: self.maximized, hidden: self.hidden, paths: self.paths }
    }

    /// Writes the split sizes of `edited`, an edit of the view's layout, into `layout`, the layout the view was made
    /// from. Panels the view left out keep their place; only the docked tree's split sizes change: floating windows
    /// have no splits, and the view may show them elsewhere than the layout keeps them.
    pub fn write_back(&self, edited: &Layout<P>, layout: &mut Layout<P>) {
        let Some(paths) = &self.paths else {
            layout.root.clone_from(&edited.root);
            return;
        };
        if let (Some(shown), Some(root)) = (edited.root.as_ref(), layout.root.as_mut()) {
            tree::apply_sizes(root, &split_sizes(shown, paths));
        }
    }
}

/// The size of every split of the view's tree `node`, with the path in the full tree that `paths` maps its own to.
fn split_sizes<P>(node: &Node<P>, paths: &HashMap<Vec<bool>, Vec<bool>>) -> Vec<(Vec<bool>, SplitSize)> {
    fn walk<P>(node: &Node<P>, at: &mut Vec<bool>, paths: &HashMap<Vec<bool>, Vec<bool>>, out: &mut Vec<(Vec<bool>, SplitSize)>) {
        let Node::Split { size, first, second, .. } = node else { return };
        if let Some(path) = paths.get(at.as_slice()) {
            out.push((path.clone(), *size));
        }
        for (side, child) in [(false, first), (true, second)] {
            at.push(side);
            walk(child, at, paths, out);
            at.pop();
        }
    }
    let mut out = Vec::new();
    walk(node, &mut Vec::new(), paths, &mut out);
    out
}

/// The layout as shown: the frame of `maximized` alone in the docked area when it is docked, with the floating windows
/// still over it, and `hide`'s panels left out. Protected panels always stay.
pub fn maximize<'a, P: Clone + Eq + Hash>(
    layout: &'a Layout<P>,
    maximized: Option<&P>,
    hide: HidePanels<'_>,
    protected: &dyn Fn(&P) -> bool,
) -> FrameView<'a, P> {
    let hidden = |panel: &P| hide.hides(panel, protected);
    // Only a docked panel maximizes its frame.
    let frame = maximized.and_then(|panel| match layout.place(panel)? {
        place @ PanelPlace::Node(_) => {
            let mut node = layout.node_of(&place)?.clone();
            // A maximized frame shows its panel, also while its row is minimized.
            if let Node::Tabs { minimized, .. } = &mut node {
                *minimized = false;
            }
            Some((panel.clone(), path_of(&place), node))
        }
        place @ PanelPlace::Dock { .. } => {
            let group = layout.group(&place)?;
            Some((panel.clone(), path_of(&place), tabs_of(group.clone())))
        }
        _ => None,
    });
    let unchanged = frame.is_none() && matches!(hide, HidePanels::None);
    if unchanged {
        return FrameView { layout: Cow::Borrowed(layout), maximized: None, hidden: Vec::new(), paths: None };
    }
    let left_out = layout.panels().into_iter().filter(|panel| hidden(panel)).cloned().collect();
    let mut paths = HashMap::new();
    // Floating windows stay over a maximized frame, as over the whole layout. A window whose panels are all hidden is
    // left out.
    let floating = layout
        .floating
        .iter()
        .filter_map(|window| {
            let column = prune_column(&window.column, &hidden)?;
            let mut shown: Floating<P> = window.clone();
            shown.column = column;
            Some(shown)
        })
        .collect();
    let (shown, kept) = match frame {
        Some((panel, path, node)) => (Layout::new(prune(&node, path, Vec::new(), &hidden, &mut paths), floating), Some(panel)),
        None => {
            let root = layout.root.as_ref().and_then(|root| prune(root, Vec::new(), Vec::new(), &hidden, &mut paths));
            (Layout::new(root, floating), None)
        }
    };
    FrameView { layout: Cow::Owned(shown), maximized: kept, hidden: left_out, paths: Some(paths) }
}

/// The path of the docked node that holds a place of the docked tree: the `Tabs` or `Stack` node, or the `Dock` node
/// of a column's group.
fn path_of(place: &PanelPlace) -> Vec<bool> {
    match place {
        PanelPlace::Node(path) | PanelPlace::Dock { path, .. } => path.clone(),
        _ => Vec::new(),
    }
}

fn visible<P>(node: &Node<P>, hidden: &dyn Fn(&P) -> bool) -> bool {
    match node {
        Node::Split { first, second, .. } => visible(first, hidden) || visible(second, hidden),
        Node::Tabs { panels, .. } => panels.iter().any(|panel| !hidden(panel)),
        Node::Stack { entries, .. } => entries.iter().any(|entry| !hidden(&entry.panel)),
        Node::Dock { columns, .. } => columns.iter().flat_map(|column| &column.groups).flat_map(|group| &group.panels).any(|panel| !hidden(panel)),
        _ => true,
    }
}

/// `group` as a frame of the tree, its tab strip hidden or shown as the group has it.
fn tabs_of<P>(group: Group<P>) -> Node<P> {
    let mut node = Node::tabs(group.panels, group.active);
    if let Node::Tabs { tabs_hidden, .. } = &mut node {
        *tabs_hidden = group.tabs_hidden;
    }
    node
}

/// `node` without hidden panels; a split with one visible side becomes that side. Records the layout path of every
/// split kept, by its path in the pruned tree.
fn prune<P: Clone + PartialEq>(
    node: &Node<P>,
    path: Vec<bool>,
    at: Vec<bool>,
    hidden: &dyn Fn(&P) -> bool,
    paths: &mut HashMap<Vec<bool>, Vec<bool>>,
) -> Option<Node<P>> {
    let child = |path: &[bool], side: bool| [path, &[side]].concat();
    match node {
        Node::Split { axis, size, first, second, .. } => match (visible(first, hidden), visible(second, hidden)) {
            (true, true) => {
                let first = prune(first, child(&path, false), child(&at, false), hidden, paths)?;
                let second = prune(second, child(&path, true), child(&at, true), hidden, paths)?;
                paths.insert(at, path);
                Some(Node::split(*axis, *size, first, second))
            }
            (true, false) => prune(first, child(&path, false), at, hidden, paths),
            (false, true) => prune(second, child(&path, true), at, hidden, paths),
            (false, false) => None,
        },
        Node::Tabs { panels, active, .. } => {
            let group = prune_group(&Group::new(panels.clone(), *active), hidden)?;
            let mut kept = node.clone();
            if let Node::Tabs { panels, active, .. } = &mut kept {
                (*panels, *active) = (group.panels, group.active);
            }
            Some(kept)
        }
        Node::Stack { entries, .. } => {
            let entries: Vec<_> = entries.iter().filter(|entry| !hidden(&entry.panel)).cloned().collect();
            (!entries.is_empty()).then(|| Node::stack(entries))
        }
        Node::Dock { side, columns, .. } => {
            let columns: Vec<Column<P>> = columns.iter().filter_map(|column| prune_column(column, hidden)).collect();
            (!columns.is_empty()).then(|| Node::dock(*side, columns))
        }
        _ => Some(node.clone()),
    }
}

/// A column without hidden panels, keeping its state; `None` when none of its panels shows.
fn prune_column<P: Clone + PartialEq>(column: &Column<P>, hidden: &dyn Fn(&P) -> bool) -> Option<Column<P>> {
    let groups: Vec<_> = column.groups.iter().filter_map(|group| prune_group(group, hidden)).collect();
    (!groups.is_empty()).then(|| {
        let mut kept = column.clone();
        kept.groups = groups;
        kept
    })
}

/// A group without hidden panels; the selected panel stays selected when it is shown.
fn prune_group<P: Clone + PartialEq>(group: &Group<P>, hidden: &dyn Fn(&P) -> bool) -> Option<Group<P>> {
    let selected = group.active_panel();
    let panels: Vec<P> = group.panels.iter().filter(|panel| !hidden(panel)).cloned().collect();
    let active = selected.and_then(|selected| panels.iter().position(|panel| panel == selected)).unwrap_or(0);
    (!panels.is_empty()).then(|| {
        let mut kept = group.clone();
        kept.panels = panels;
        kept.active = active;
        kept
    })
}

/// One outer edge of the docked area where a dropped group wraps the whole edge area.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct EdgeBand {
    /// The side in reading order.
    pub side: DockSide,
    /// The edge area the drop wraps.
    pub area: Rect,
    /// The strip along the area's edge that takes the drop.
    pub band: Rect,
    /// The area's edge the band runs along: the drop line, a rect without thickness.
    pub line: Rect,
    /// The area is narrower than the part between the docks: the canvas column.
    pub narrowed: bool,
}

/// The bands of the outer edges that take a frame (`DockConfig::takes_frame_at`), for the leaves of a layout as drawn, each
/// as its tree path and rect. An edge area is the node `Layout::edge_path` names, with `canvas` marking the panels it
/// narrows to. Without side zones the band is the edge band, with them the side edge band; either is at most a quarter of
/// the area.
pub fn edge_bands<P: Clone + Eq + Hash>(
    layout: &Layout<P>,
    leaves: &[(Vec<bool>, Rect)],
    canvas: &dyn Fn(&P) -> bool,
    config: &DockConfig,
    sizes: &DockSizes,
    rtl: bool,
) -> Vec<EdgeBand> {
    let Some(root) = layout.root.as_ref() else { return Vec::new() };
    [DockSide::Top, DockSide::Bottom, DockSide::Start, DockSide::End]
        .into_iter()
        .filter(|side| config.takes_frame_at(*side))
        .filter_map(|side| {
            let path = layout.edge_path(side, canvas);
            node_at(root, &path)?;
            let area = leaves.iter().filter(|(leaf, _)| leaf.starts_with(&path)).map(|(_, rect)| *rect).reduce(|all, rect| all.union(rect))?;
            let depth = if config.side_edge_zones { sizes.side_edge_band } else { sizes.edge_band };
            let depth = depth.min(area.width() / 4.0).min(area.height() / 4.0);
            let left = matches!((side, rtl), (DockSide::Start, false) | (DockSide::End, true));
            let right = matches!((side, rtl), (DockSide::End, false) | (DockSide::Start, true));
            let (band, line) = if left {
                (Rect::from_min_size(area.min, Vec2::new(depth, area.height())), Rect::from_x_y_ranges(area.left()..=area.left(), area.y_range()))
            } else if right {
                (
                    Rect::from_min_max(Pos2::new(area.right() - depth, area.top()), area.max),
                    Rect::from_x_y_ranges(area.right()..=area.right(), area.y_range()),
                )
            } else if side == DockSide::Top {
                (Rect::from_min_size(area.min, Vec2::new(area.width(), depth)), Rect::from_x_y_ranges(area.x_range(), area.top()..=area.top()))
            } else {
                (
                    Rect::from_min_max(Pos2::new(area.left(), area.bottom() - depth), area.max),
                    Rect::from_x_y_ranges(area.x_range(), area.bottom()..=area.bottom()),
                )
            };
            Some(EdgeBand { side, area, band, line, narrowed: layout.edge_narrows(side, canvas) })
        })
        .collect()
}

impl EdgeBand {
    /// The parts of the band that `cover`, a dock that lies over the area, leaves bare along the band's edge: up to two,
    /// before and after the cover. A band the cover does not reach stays as it is.
    pub fn beside(self, cover: Rect) -> Vec<Self> {
        if !self.band.intersect(cover).is_positive() {
            return vec![self];
        }
        let upright = matches!(self.side, DockSide::Start | DockSide::End);
        let (along, covered) = if upright { (self.band.y_range(), cover.y_range()) } else { (self.band.x_range(), cover.x_range()) };
        let (before, after) = (egui::Rangef::new(along.min, covered.min), egui::Rangef::new(covered.max, along.max));
        let part = |bare: egui::Rangef| {
            let cut = |rect: Rect| if upright { Rect::from_x_y_ranges(rect.x_range(), bare) } else { Rect::from_x_y_ranges(bare, rect.y_range()) };
            EdgeBand { band: cut(self.band), line: cut(self.line), ..self.clone() }
        };
        [before, after].into_iter().filter(|bare| bare.span() > 0.0).map(part).collect()
    }
}

/// Registers the bands as the dock's edge spots, for the next pass's drops; over a tab strip each reaches
/// `strip_reach` from its edge (`DockSizes::strip_reach`).
pub fn register_edge_bands<P: Clone + PartialEq + Debug + Send + Sync + 'static>(ctx: &Context, dock: Id, bands: &[EdgeBand], strip_reach: f32) {
    for band in bands {
        DockTargets::<P>::register_band(ctx, dock, DockSpot::Edge(band.side), band.band, band.line, strip_reach);
    }
}

/// The split of rows whose divider runs along the bottom of a frame.
pub(super) struct RowSplit {
    /// The split's tree path.
    pub path: Vec<bool>,
    /// The split's size.
    pub size: SplitSize,
}

/// The split of rows whose divider runs along the bottom of the frame that holds `panel`; `None` when no row lies
/// under the frame, and for a panel outside the docked tree's frames.
pub(super) fn split_below<P: Clone + Eq + Hash>(layout: &Layout<P>, panel: &P) -> Option<RowSplit> {
    let root = layout.root.as_ref()?;
    let PanelPlace::Node(frame) = layout.place(panel)? else { return None };
    (0..frame.len()).rev().filter(|depth| frame.get(*depth) == Some(&false)).find_map(|depth| {
        let path = frame.get(..depth)?;
        match node_at(root, path)? {
            Node::Split { axis: Axis::Y, size, .. } => Some(RowSplit { path: path.to_vec(), size: *size }),
            _ => None,
        }
    })
}

/// The boundary between the canvas and the row of panels under it, where a drop adds a row between them.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RowBand<P> {
    /// The canvas panel above the boundary.
    pub canvas: P,
    /// A panel of the row below it.
    pub below: P,
    /// The strip along the canvas's bottom edge, down to the row, that takes the drop.
    pub band: Rect,
    /// The line between the canvas and the row, a rect without height.
    pub line: Rect,
}

/// The bands of the boundaries between the canvases and the rows under them, for the leaves of a layout as drawn (each
/// its tree path and rect), with `canvas` marking the canvas panels and `accepts` those that take frames beside them.
/// A band ends where the row starts, so the row's tab strip takes tabs over its whole height. No band lies between two
/// canvases, and none where `config.drop_edges` allows no rows at the bottom.
pub fn row_bands<P: Clone + Eq + Hash>(
    layout: &Layout<P>,
    leaves: &[(Vec<bool>, Rect)],
    canvas: &dyn Fn(&P) -> bool,
    accepts: &dyn Fn(&P) -> bool,
    config: &DockConfig,
    sizes: &DockSizes,
) -> Vec<RowBand<P>> {
    let Some(root) = layout.root.as_ref().filter(|_| config.drop_edges.contains(DockSide::Bottom)) else { return Vec::new() };
    let band_under = |shown: &P| {
        let PanelPlace::Node(frame) = layout.place(shown)? else { return None };
        let mut row = split_below(layout, shown)?.path;
        row.push(true);
        let under = tree_panels(node_at(root, &row)?);
        let below = (*under.first()?).clone();
        if under.into_iter().any(canvas) {
            return None;
        }
        let above = leaves.iter().find(|(path, _)| *path == frame)?.1;
        let top = leaves.iter().filter(|(path, _)| path.starts_with(&row)).map(|(_, rect)| rect.top()).reduce(f32::min)?;
        let depth = (sizes.seam_band * 0.5).min(above.height() / 4.0);
        // A rect contains its bottom line, so the band stops short of the line the strip starts on.
        let bottom = top.max(above.bottom()).next_down();
        let band = Rect::from_x_y_ranges(above.x_range(), (above.bottom() - depth)..=bottom);
        let line = Rect::from_x_y_ranges(above.x_range(), egui::Rangef::point(above.bottom().midpoint(bottom)));
        Some(RowBand { canvas: shown.clone(), below, band, line })
    };
    tree_panels(root).into_iter().filter(|panel| canvas(panel) && accepts(panel)).filter_map(band_under).collect()
}

/// Registers the band as the dock's spot for a new row under the canvas, for the next pass's drops.
pub fn register_row_band<P: Clone + PartialEq + Debug + Send + Sync + 'static>(ctx: &Context, dock: Id, row: &RowBand<P>) {
    DockTargets::<P>::register_band(ctx, dock, DockSpot::row(row.canvas.clone(), row.below.clone()), row.band, row.line, row.band.height());
}
