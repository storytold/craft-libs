//! A dock drop's mark is the region the dragged panel takes once dropped: the rect the area then gives its group.

use super::Numbered;
use craft_behavior::Axis;
use craft_behavior::dock::{Column, DockEdge, Group, Layout, Node, Permissions, SplitSize, Workspace};
use craft_ui::contract::{Bind, BodyCx, PlainData, Role, Tracked};
use craft_ui::docking::{
    DockConfig, DockPanels, DockSizes, DragUnit, FloatSpace, GroupAt, GroupDrag, HidePanels, PanelKey, PanelSpec, PanelSpecs, WindowColumn,
    float_drop,
};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::drag::{self, DropMark};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Shape, Ui, Vec2};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::Arc;

pub(super) const ROOM: Vec2 = Vec2::new(800.0, 500.0);
pub(super) const SLACK: f32 = 0.5;

/// Each group's rect as the area last showed it, by the group's panels.
pub(super) type Shown = Rc<RefCell<HashMap<Vec<usize>, Rect>>>;

/// Records the rect of every group the area shows and leaves the group to the dock.
pub(super) struct Panels {
    pub(super) shown: Shown,
}

impl DockPanels<usize> for Panels {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn group_view(&mut self, panels: &[usize], _: usize, _: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        if let GroupAt::Show(rect) = at {
            self.shown.borrow_mut().insert(panels.to_vec(), rect);
        }
        None
    }
}

pub(super) struct Bed {
    pub(super) fixture: Fixture,
    pub(super) workspace: Rc<RefCell<Arc<Workspace<usize>>>>,
    pub(super) shown: Shown,
}

/// `[1, 2]` beside `[3]`.
pub(super) fn row() -> Node<usize> {
    Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![1, 2], 0), Node::tabs(vec![3], 0))
}

/// The row under `[4]`.
fn bed() -> Bed {
    bed_on(Node::split(Axis::Y, SplitSize::Ratio(0.3), Node::tabs(vec![4], 0), row()))
}

fn bed_on(root: Node<usize>) -> Bed {
    bed_with(root, Numbered)
}

fn bed_with(root: Node<usize>, specs: impl PanelSpecs<usize> + 'static) -> Bed {
    bed_in(ROOM, Layout::new(Some(root), Vec::new()), specs, DockConfig::default())
}

/// `layout` with the panels of `specs` in a dock of `config` that fills `room`.
pub(super) fn bed_in(room: Vec2, layout: Layout<usize>, specs: impl PanelSpecs<usize> + 'static, config: DockConfig) -> Bed {
    bed_maximizing(None, room, layout, specs, config)
}

/// [`bed_in`] with the frame of `maximized` alone.
pub(super) fn bed_maximizing(
    maximized: Option<usize>,
    room: Vec2,
    layout: Layout<usize>,
    specs: impl PanelSpecs<usize> + 'static,
    config: DockConfig,
) -> Bed {
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
    let shown: Shown = Rc::default();
    let (held, seen, specs) = (Rc::clone(&workspace), Rc::clone(&shown), Tracked::new(specs));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        let mut panels = Panels { shown: Rc::clone(&seen) };
        let mut area = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, config.clone());
        if let Some(panel) = maximized {
            area = area.maximized(panel);
        }
        area.show(ui);
        *held.borrow_mut() = workspace;
    });
    fixture.room(room).settle();
    Bed { fixture, workspace, shown }
}

pub(super) fn tab(bed: &Bed, panel: usize) -> Rect {
    let tree = bed.fixture.tree();
    let name = format!("Panel {panel}");
    bed.fixture
        .by_role(Role::TAB)
        .into_iter()
        .find(|tab| craft_ui::testing::access::name(tree, tab.node) == Some(name.as_str()))
        .map(|tab| tab.rect)
        .unwrap_or_else(|| panic!("the tab of panel {panel} shows"))
}

/// Drags the tab of `panel` to `to` and returns the mark shown there, then releases it.
pub(super) fn drop_tab(bed: &mut Bed, panel: usize, to: Pos2) -> DropMark {
    let from = tab(bed, panel).center();
    bed.fixture.frame(vec![moved(from)]);
    bed.fixture.frame(vec![press(from)]);
    for step in 1..=4 {
        bed.fixture.frame(vec![moved(from + (to - from) * (step as f32 / 4.0))]);
    }
    bed.fixture.frame(Vec::new());
    let mark = drag::mark(bed.fixture.ctx()).expect("the dock takes the drop");
    bed.fixture.frame(vec![release(to)]);
    bed.fixture.settle();
    mark
}

/// Presses the tab of `panel` and drags it to `to`, holding the button there.
pub(super) fn hold_tab_at(bed: &mut Bed, panel: usize, to: Pos2) {
    let from = tab(bed, panel).center();
    hold_at(bed, from, to);
}

/// Presses the empty room of the strip over the group of `panel` and drags the group to `to`, holding the button there.
fn hold_group_at(bed: &mut Bed, panel: usize, to: Pos2) {
    let (group, tab) = (group_rect(bed, panel), tab(bed, panel));
    hold_at(bed, Pos2::new((tab.right() + group.right()) / 2.0, tab.center().y), to);
    assert!(drag::active::<GroupDrag<usize>>(bed.fixture.ctx()).is_some(), "the strip's empty room drags the group");
}

/// Presses `from` and drags to `to`, holding the button there.
pub(super) fn hold_at(bed: &mut Bed, from: Pos2, to: Pos2) {
    bed.fixture.frame(vec![moved(from)]);
    bed.fixture.frame(vec![press(from)]);
    for step in 1..=4 {
        bed.fixture.frame(vec![moved(from + (to - from) * (step as f32 / 4.0))]);
    }
    bed.fixture.frame(Vec::new());
}

/// The rect the area shows the group of `panel` in.
pub(super) fn group_rect(bed: &Bed, panel: usize) -> Rect {
    let layout = bed.workspace.borrow().layout().clone();
    let place = layout.place(&panel).expect("the panel is docked");
    let Some(Node::Tabs { panels, .. }) = layout.node_of(&place) else { panic!("panel {panel} is in a tab group") };
    *bed.shown.borrow().get(panels).unwrap_or_else(|| panic!("the group {panels:?} was shown"))
}

pub(super) fn same(a: Rect, b: Rect) -> bool {
    (a.min - b.min).length() <= SLACK && (a.max - b.max).length() <= SLACK
}

/// A point in the bottom zone of a docked group's body, for a group clear of the layout's bottom edge band.
pub(super) fn foot(group: Rect) -> Pos2 {
    Pos2::new(group.center().x, group.bottom() - 12.0)
}

#[trial]
fn a_tab_dropped_beside_a_group_marks_the_rect_its_group_takes() {
    let mut bed = bed();
    let top = group_rect(&bed, 4);
    let mark = drop_tab(&mut bed, 2, foot(top));
    let DropMark::Region { area, line: None, .. } = mark else { panic!("a side drop marks a region without a line: {mark:?}") };
    let placed = group_rect(&bed, 2);
    assert!(placed.top() > top.top() && placed.bottom() <= top.bottom() + SLACK, "the tab went below the top group: {placed:?}");
    assert!(same(area, placed), "the mark {area:?} is the rect the dropped panel's group took: {placed:?}");
}

#[trial]
fn a_tab_joining_a_group_marks_the_group_and_its_tab_line_and_a_reorder_marks_the_line_only() {
    let mut bed = bed();
    let target = tab(&bed, 3);
    let mark = drop_tab(&mut bed, 2, Pos2::new(target.right() + 20.0, target.center().y));
    let DropMark::Region { area, line: Some(_), .. } = mark else { panic!("a tab join marks a region with its tab line: {mark:?}") };
    let joined = group_rect(&bed, 2);
    assert_eq!(joined, group_rect(&bed, 3), "the tab joined the right group");
    assert!(same(area, joined), "the mark {area:?} is the rect of the group it joined: {joined:?}");

    let after = tab(&bed, 2);
    let mark = drop_tab(&mut bed, 3, Pos2::new(after.right() + 10.0, after.center().y));
    assert!(matches!(mark, DropMark::Line { .. }), "a reorder inside its own strip marks its line only: {mark:?}");
}

/// A tab that joins a group whose rect grows once its own group goes marks the group as it is under the pointer, as
/// production did, not the larger rect the group takes after the drop.
#[trial]
fn a_tab_joining_a_group_marks_the_group_as_shown_now_not_the_rect_it_grows_to() {
    let mut bed = bed();
    let before = group_rect(&bed, 3);
    let target = tab(&bed, 3);
    let mark = drop_tab(&mut bed, 4, Pos2::new(target.right() + 20.0, target.center().y));
    let DropMark::Region { area, line: Some(_), .. } = mark else { panic!("a tab join marks a region with its tab line: {mark:?}") };
    let after = group_rect(&bed, 4);
    assert_eq!(after, group_rect(&bed, 3), "the tab joined the right group");
    assert!(after.height() > before.height() + SLACK, "the group grew once the top group went: {before:?} -> {after:?}");
    assert!(same(area, before), "the mark {area:?} is the group as it was under the pointer: {before:?}");
}

/// A tab drag names its panel inside the region a drop takes, at the region's top, as group drags do; no badge with
/// the name follows the pointer.
#[trial]
fn a_tab_drag_names_its_panel_inside_the_drop_region_and_not_by_the_pointer() {
    let mut bed = bed();
    let own = tab(&bed, 2);
    let to = foot(group_rect(&bed, 4));
    hold_tab_at(&mut bed, 2, to);
    let Some(DropMark::Region { area, .. }) = drag::mark(bed.fixture.ctx()) else { panic!("the dock marks the region below the top group") };
    assert!(to.y > area.center().y, "the pointer {to:?} is in the region's lower half: {area:?}");
    let names: Vec<Rect> = bed
        .fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            Shape::Text(text) if text.galley.text() == "Panel 2" => Some(shape.visual_bounding_rect()),
            _ => None,
        })
        .filter(|rect| !own.intersects(*rect))
        .collect();
    assert!(!names.is_empty(), "the panel's name shows while it is dragged");
    for name in &names {
        // The pointer is in the region's lower half, so a badge beside it would be too.
        assert!(area.contains_rect(*name) && name.bottom() < area.center().y, "the name {name:?} sits at the top of the region {area:?}");
    }
    bed.fixture.frame(vec![release(to)]);
    bed.fixture.settle();
}

/// A strip along the layout's top edge takes tab joins: the band there, where a drop adds a full-width row, reaches
/// into the strip only near the edge.
#[trial]
fn a_tab_dropped_on_a_strip_at_the_layouts_top_edge_joins_its_group_and_the_edge_still_takes_a_row() {
    let mut bed = bed_on(row());
    let target = tab(&bed, 3);
    let mark = drop_tab(&mut bed, 2, Pos2::new(target.right() + 20.0, target.center().y));
    assert!(matches!(mark, DropMark::Region { line: Some(_), .. }), "a drop on the top strip is a tab join: {mark:?}");
    assert_eq!(group_rect(&bed, 2), group_rect(&bed, 3), "the tab joined the top-right group");

    let area = group_rect(&bed, 1).union(group_rect(&bed, 3));
    let mark = drop_tab(&mut bed, 1, Pos2::new(target.right() + 20.0, area.top() + 1.0));
    let DropMark::Region { area: row, line: None, .. } = mark else { panic!("the top edge marks the row a drop adds: {mark:?}") };
    assert!((row.width() - area.width()).abs() <= SLACK, "the edge drop takes the full width {area:?}: {row:?}");
    assert!(group_rect(&bed, 1).width() >= area.width() - SLACK, "the panel went to a full-width row on top");
}

/// The panels of `canvases` are canvases, which take frames beside them when `splits`.
#[derive(PlainData)]
pub(super) struct Canvas {
    pub(super) canvases: &'static [usize],
    pub(super) splits: bool,
}

impl PanelSpecs<usize> for Canvas {
    fn spec(&self, panel: &usize) -> PanelSpec {
        let spec = PanelSpec::new(format!("Panel {panel}"));
        if self.canvases.contains(panel) { spec.canvas() } else { spec }
    }

    fn permissions(&self, panel: &usize) -> Permissions {
        if self.canvases.contains(panel) { Permissions::PROTECTED.accepts_splits(self.splits) } else { Permissions::ALL }
    }
}

/// The canvas beside the frame of `[4, 5]`, over the row of `[2, 3]`.
fn canvas_over_a_row(splits: bool) -> Bed {
    let above = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::tabs(vec![4, 5], 0));
    bed_with(Node::split(Axis::Y, SplitSize::Ratio(0.7), above, Node::tabs(vec![2, 3], 0)), Canvas { canvases: &[1], splits })
}

fn is_docked(bed: &Bed, panel: usize) -> bool {
    let workspace = bed.workspace.borrow();
    !workspace.layout().floating.iter().any(|window| window.contains(&panel))
}

/// storytold/photocraft#28296: the boundary between the canvas and the row under it takes a panel as a row between
/// them, as wide as the canvas and with its room from the canvas; the row's own strip still joins its tabs.
#[trial]
fn a_tab_dropped_on_the_boundary_under_the_canvas_makes_a_row_above_the_one_there() {
    let mut bed = canvas_over_a_row(true);
    let (canvas, row) = (group_rect(&bed, 1), group_rect(&bed, 2));
    let boundary = |canvas: Rect| Pos2::new(canvas.center().x, canvas.bottom() - 1.0);
    let mark = drop_tab(&mut bed, 5, boundary(canvas));
    let DropMark::Slot { line: Some([from, end]), .. } = mark else { panic!("the boundary marks the line the row goes in at: {mark:?}") };
    let placed = group_rect(&bed, 5);
    assert!(from.y == end.y && from.y >= canvas.bottom() - SLACK && from.y <= row.top() + SLACK, "between the canvas and the row: {from:?} {end:?}");
    assert!((from.x - placed.left()).abs() <= SLACK && (end.x - placed.right()).abs() <= SLACK, "as wide as the new row {placed:?}");
    assert!((placed.width() - canvas.width()).abs() <= SLACK, "as wide as the canvas {canvas:?}: {placed:?}");
    assert!(placed.top() >= group_rect(&bed, 1).bottom() && placed.bottom() <= row.top() + SLACK, "between the canvas and the row: {placed:?}");
    assert!(same(group_rect(&bed, 2), row), "the row below keeps its place: {row:?}");

    // The top row's group on its own boundary stays where it is and does not float.
    let kept = bed.workspace.borrow().layout().clone();
    let to = boundary(group_rect(&bed, 1));
    hold_group_at(&mut bed, 5, to);
    assert!(drag::mark(bed.fixture.ctx()).is_none(), "a drop that moves nothing shows no mark");
    bed.fixture.frame(vec![release(to)]);
    bed.fixture.settle();
    assert_eq!(*bed.workspace.borrow().layout(), kept);

    let strip = tab(&bed, 3);
    drop_tab(&mut bed, 5, Pos2::new(strip.right() + 20.0, strip.center().y));
    assert_eq!(group_rect(&bed, 5), group_rect(&bed, 2), "the row's strip takes the panel as a tab");
    assert!(same(group_rect(&bed, 1), canvas), "the canvas takes the room of the row that went");
}

/// The lower of two rows dropped on the boundary under the canvas goes above the other, which keeps its height whatever
/// the unit of the split over it.
#[trial]
fn a_lower_row_moved_to_the_boundary_under_the_canvas_leaves_the_other_row_its_height() {
    for size in [SplitSize::Ratio(0.5), SplitSize::FixedFirst(180.0), SplitSize::FixedSecond(150.0)] {
        let above = Node::split(Axis::Y, size, Node::tabs(vec![1], 0), Node::tabs(vec![2, 3], 0));
        let mut bed = bed_with(Node::split(Axis::Y, SplitSize::Ratio(0.75), above, Node::tabs(vec![4], 0)), Canvas { canvases: &[1], splits: true });
        let (canvas, row) = (group_rect(&bed, 1), group_rect(&bed, 2));
        drop_tab(&mut bed, 4, Pos2::new(canvas.center().x, canvas.bottom() - 1.0));
        let kept = group_rect(&bed, 2);
        assert!(group_rect(&bed, 4).bottom() <= kept.top() + SLACK, "the moved row is above the other");
        assert!((kept.height() - row.height()).abs() <= SLACK, "{size:?}: the other row keeps its height: {row:?} -> {kept:?}");
    }
}

/// With two canvases side by side, the one with a row under it takes a row there, though the other comes first.
#[trial]
fn a_second_canvas_with_a_row_under_it_takes_a_row_on_its_boundary() {
    let right = Node::split(Axis::Y, SplitSize::Ratio(0.6), Node::tabs(vec![6], 0), Node::tabs(vec![2, 3], 0));
    let rest = Node::split(Axis::X, SplitSize::Ratio(0.6), right, Node::tabs(vec![4, 5], 0));
    let root = Node::split(Axis::X, SplitSize::Ratio(0.3), Node::tabs(vec![1], 0), rest);
    let mut bed = bed_with(root, Canvas { canvases: &[1, 6], splits: true });
    let (canvas, row) = (group_rect(&bed, 6), group_rect(&bed, 2));
    drop_tab(&mut bed, 5, Pos2::new(canvas.center().x, canvas.bottom() - 1.0));
    let placed = group_rect(&bed, 5);
    assert!(placed.top() >= group_rect(&bed, 6).bottom() && placed.bottom() <= row.top() + SLACK, "between that canvas and its row: {placed:?}");
    // A drop on the canvas's own bottom zone halves it instead.
    assert!(placed.height() * 2.0 < group_rect(&bed, 6).height(), "the canvas keeps most of its room: {placed:?}");
}

/// The group of the one row under the canvas dropped on its own boundary stays, and a canvas that takes no frames
/// beside it takes none there either: the release floats the panel, as elsewhere over that canvas.
#[trial]
fn the_only_row_stays_on_its_boundary_and_a_canvas_without_splits_takes_no_row_there() {
    let mut bed = bed_with(
        Node::split(Axis::Y, SplitSize::Ratio(0.7), Node::tabs(vec![1], 0), Node::tabs(vec![2], 0)),
        Canvas { canvases: &[1], splits: true },
    );
    let kept = bed.workspace.borrow().layout().clone();
    let canvas = group_rect(&bed, 1);
    let to = Pos2::new(canvas.center().x, canvas.bottom() - 1.0);
    hold_group_at(&mut bed, 2, to);
    bed.fixture.frame(vec![release(to)]);
    bed.fixture.settle();
    assert_eq!(*bed.workspace.borrow().layout(), kept);

    let mut bed = canvas_over_a_row(false);
    let canvas = group_rect(&bed, 1);
    drop_tab(&mut bed, 5, Pos2::new(canvas.center().x, canvas.bottom() - 1.0));
    assert!(!is_docked(&bed, 5));
}

/// The canvas 1 and panel 9, which takes frames beside it when `splits`.
#[derive(PlainData)]
struct AroundNine {
    splits: bool,
}

impl PanelSpecs<usize> for AroundNine {
    fn spec(&self, panel: &usize) -> PanelSpec {
        Canvas { canvases: &[1], splits: true }.spec(panel)
    }

    fn permissions(&self, panel: &usize) -> Permissions {
        let permissions = Canvas { canvases: &[1], splits: true }.permissions(panel);
        if *panel == 9 { permissions.accepts_splits(self.splits) } else { permissions }
    }
}

/// `above` over the row `[2]` and the row `[4]`.
fn over_rows(above: Node<usize>) -> Node<usize> {
    let upper = Node::split(Axis::Y, SplitSize::Ratio(0.7), above, Node::tabs(vec![2], 0));
    Node::split(Axis::Y, SplitSize::Ratio(0.75), upper, Node::tabs(vec![4], 0))
}

/// `root` in a dock with the canvas 1 that hides panel 9, which takes frames beside it when `splits`.
fn bed_hiding_nine(root: Node<usize>, splits: bool) -> Bed {
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let shown: Shown = Rc::default();
    let keep: Tracked<BTreeSet<PanelKey>> = Tracked::new([1, 2, 4, 5].iter().map(PanelKey::of::<usize>).collect());
    let specs = Tracked::new(AroundNine { splits });
    let (held, seen) = (Rc::clone(&workspace), Rc::clone(&shown));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        let mut panels = Panels { shown: Rc::clone(&seen) };
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default()).hide(HidePanels::Except(&keep)).show(ui);
        *held.borrow_mut() = workspace;
    });
    fixture.room(ROOM).settle();
    Bed { fixture, workspace, shown }
}

/// `above` over the hidden row `[9]`.
fn over_nine(above: Node<usize>) -> Node<usize> {
    Node::split(Axis::Y, SplitSize::Ratio(0.7), above, Node::tabs(vec![9], 0))
}

/// `canvas` beside the frame of `[5]`.
fn beside_five(canvas: Node<usize>) -> Node<usize> {
    Node::split(Axis::X, SplitSize::Ratio(0.6), canvas, Node::tabs(vec![5], 0))
}

/// The panels of the docked tree from top to bottom, the hidden ones too.
fn rows(bed: &Bed) -> Vec<usize> {
    let workspace = bed.workspace.borrow();
    craft_behavior::dock::tree_panels(workspace.layout().root.as_ref().expect("a docked tree")).into_iter().copied().collect()
}

/// #11439: a hidden row between the canvas and the row under it stays above a row dropped on the boundary the user sees.
#[trial]
fn a_row_dropped_on_the_boundary_under_the_canvas_goes_below_a_hidden_row() {
    let canvas = || Node::tabs(vec![1], 0);
    for (above, expected) in [(over_nine(canvas()), vec![1, 9, 4, 2]), (beside_five(over_nine(canvas())), vec![1, 9, 4, 5, 2])] {
        let mut bed = bed_hiding_nine(over_rows(above), true);
        let (canvas, row) = (group_rect(&bed, 1), group_rect(&bed, 2));
        let boundary = Pos2::new(canvas.center().x, canvas.bottom() - 1.0);
        drop_tab(&mut bed, 4, boundary);
        assert_eq!(rows(&bed), expected, "the lower row goes in at the boundary the user sees");
        let (placed, below) = (group_rect(&bed, 4), group_rect(&bed, 2));
        assert!((placed.width() - canvas.width()).abs() <= SLACK, "as wide as the canvas {canvas:?}: {placed:?}");
        assert!(placed.top() >= group_rect(&bed, 1).bottom() && placed.bottom() <= below.top() + SLACK, "between the canvas and the row: {placed:?}");
        assert!((below.height() - row.height()).abs() <= SLACK, "the row below keeps its height: {row:?} -> {below:?}");
    }
}

/// A new row is as wide as the canvas, so it goes above a hidden row that also runs under the frame beside the canvas.
#[trial]
fn a_new_row_under_the_canvas_keeps_its_width_over_a_wider_hidden_row() {
    let mut bed = bed_hiding_nine(over_rows(over_nine(beside_five(Node::tabs(vec![1], 0)))), true);
    let canvas = group_rect(&bed, 1);
    drop_tab(&mut bed, 4, Pos2::new(canvas.center().x, canvas.bottom() - 1.0));
    assert_eq!(rows(&bed), [1, 4, 5, 9, 2]);
    let placed = group_rect(&bed, 4);
    assert!((placed.width() - canvas.width()).abs() <= SLACK, "as wide as the canvas {canvas:?}: {placed:?}");
}

/// #11439: the row under the canvas dropped on its own boundary keeps its place among the hidden rows, wherever the tree
/// holds them, with a row under it and as the only visible row.
#[trial]
fn a_row_on_its_own_boundary_stays_below_a_hidden_row() {
    let row = |panel| Node::tabs(vec![panel], 0);
    let under_nine = Node::split(Axis::Y, SplitSize::Ratio(0.3), row(9), Node::split(Axis::Y, SplitSize::Ratio(0.5), row(2), row(4)));
    for (root, splits) in [
        (over_rows(over_nine(row(1))), true),
        (over_rows(over_nine(row(1))), false),
        (Node::split(Axis::Y, SplitSize::Ratio(0.5), over_nine(row(1)), row(2)), true),
        (Node::split(Axis::Y, SplitSize::Ratio(0.5), row(1), under_nine), true),
    ] {
        let mut bed = bed_hiding_nine(root, splits);
        let kept = bed.workspace.borrow().layout().clone();
        let canvas = group_rect(&bed, 1);
        let boundary = Pos2::new(canvas.center().x, canvas.bottom() - 1.0);
        hold_group_at(&mut bed, 2, boundary);
        assert!(drag::mark(bed.fixture.ctx()).is_none(), "a drop that moves nothing shows no mark: {kept:?}");
        bed.fixture.frame(vec![release(boundary)]);
        bed.fixture.settle();
        assert_eq!(*bed.workspace.borrow().layout(), kept);
    }
}

/// A hidden row that takes no frames beside it does not hold up a drop on the boundary the user sees.
#[trial]
fn a_hidden_row_that_refuses_splits_does_not_refuse_a_row_under_the_canvas() {
    let mut bed = bed_hiding_nine(over_rows(over_nine(Node::tabs(vec![1], 0))), false);
    let canvas = group_rect(&bed, 1);
    drop_tab(&mut bed, 4, Pos2::new(canvas.center().x, canvas.bottom() - 1.0));
    let placed = group_rect(&bed, 4);
    assert!(placed.top() >= group_rect(&bed, 1).bottom() && placed.bottom() <= group_rect(&bed, 2).top() + SLACK, "{placed:?}");
}

/// A tab dropped at the window edge beside a start dock makes a new outer column there: the band centred on the
/// outermost column's start edge reaches the window edge, so the drop does not need room the dock lacks.
#[trial]
fn a_tab_dropped_at_the_window_edge_beside_a_start_dock_makes_a_new_outer_column() {
    let start = Node::dock(DockEdge::Start, vec![Column::new(vec![Group::new(vec![1], 0)]).with_width(150.0)]);
    let end = Node::dock(DockEdge::End, vec![Column::new(vec![Group::new(vec![3, 4], 0)]).with_width(150.0)]);
    let rest = Node::split(Axis::X, SplitSize::Ratio(0.7), Node::tabs(vec![2], 0), end);
    let mut bed = bed_on(Node::split(Axis::X, SplitSize::FixedFirst(150.0), start, rest));
    // The dock area fills the room from its origin, so x = 3 is 3 pt from the window edge.
    drop_tab(&mut bed, 4, Pos2::new(3.0, ROOM.y * 0.5));
    let layout = bed.workspace.borrow().layout().clone();
    let path = layout.dock_path(DockEdge::Start).expect("the start dock stays");
    let Some(Node::Dock { columns, .. }) = craft_behavior::dock::node_at(layout.root.as_ref().unwrap(), &path) else { panic!("a start dock") };
    let panels: Vec<Vec<usize>> = columns.iter().map(|column| column.groups.iter().flat_map(|group| group.panels.clone()).collect()).collect();
    assert_eq!(panels, vec![vec![4], vec![1]], "the dropped panel is a new column on the window-edge side of the docked one");
    assert!(tab(&bed, 4).right() <= tab(&bed, 1).left() + SLACK, "the new column shows outside the old one");
}

/// A drop that floats a panel in open room marks the region the window takes, as a docked drop marks its group's: one
/// outline with a light fill around the pointer, where the window lands.
#[trial]
fn a_float_drop_marks_the_region_its_window_takes_under_the_pointer() {
    let space = FloatSpace::new(Rect::from_min_size(Pos2::ZERO, ROOM), &super::sizes(4.0, 60.0, 20.0));
    let at = Pos2::new(400.0, 250.0);
    let dropped = float_drop(&DragUnit::Panel(2_usize), &space, at, Some(Vec2::new(52.0, 400.0)), None, false);
    let DropMark::Region { area, line: None, .. } = dropped.mark else { panic!("a float marks a region: {:?}", dropped.mark) };
    assert!(area.contains(at), "the region {area:?} lies under the pointer {at:?}");
}

/// A float area shorter than a collapsed strip limits its position without shrinking the mark or the chip's clear area.
#[trial]
fn a_collapsed_strip_taller_than_the_float_area_marks_the_whole_landed_strip() {
    let sizes = DockSizes::of(&egui::Context::default());
    let strip = Vec2::new(sizes.iconic_least, sizes.strip * 4.0);
    let space = FloatSpace::new(Rect::from_min_size(Pos2::ZERO, Vec2::new(ROOM.x, strip.y / 2.0)), &sizes);
    for rtl in [false, true] {
        for share in [0.25, 0.75] {
            let column = Column::new(vec![Group::new(vec![2_usize], 0)]).with_iconic(true);
            let mut layout = Layout::new(Some(Node::dock(DockEdge::Start, vec![column])), Vec::new());
            let at = Pos2::new(space.area.width() * share, space.area.center().y);
            let dropped = float_drop(&DragUnit::Column(2), &space, at, None, Some(strip), rtl);
            let DropMark::Region { area, .. } = dropped.mark else { panic!("the float marks its strip") };
            let clear = dropped.beside.expect("the chip keeps off the strip").clear;
            layout.apply(dropped.action).expect("the column floats");
            let window = layout.floating.first().expect("the floated window exists");
            let edge = window.edge.expect("the collapsed window keeps to an edge");
            let landed = WindowColumn::collapsed(edge, strip, (strip.x, strip.x))
                .shown(window.rect, space.chrome, rtl)
                .expect("the collapsed window shows its strip");
            assert!(landed.height() > space.area.height(), "the strip remains taller than the float area");
            assert!(area.contains_rect(landed) && landed.contains_rect(area), "the mark {area:?} matches the landed strip {landed:?}");
            assert!(
                clear.contains_rect(landed) && landed.contains_rect(clear),
                "the chip's clear area {clear:?} matches the landed strip {landed:?}"
            );
        }
    }
}
