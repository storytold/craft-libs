//! Dock columns: room sharing between groups, and a dock side's total width shared between its columns.

use craft_behavior::dock::{
    Action, Column, DockEdge, DockPlacement, Floating, Group, Layout, Node, Permissions, SplitSize, StackEntry, Target, Workspace, node_at,
};
use craft_behavior::{Axis, CancelReason, EditEvent, EditPolicy, Mixed};
use craft_theme::{AppSizes, SizeValue};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, Pad, PlainData, Role, Show as _, ShowContainer as _, SizeLimits, Tracked, Validity};
use craft_ui::display::Text;
use craft_ui::docking::{
    ColumnCards, DividerKind, DockConfig, DockGrid, DockHeights, DockPanels, DockSizes, GroupAt, GroupSize, HidePanels, IconicMode, PanelSpec,
    PanelSpecs, SourceKind, group_heights,
};
use craft_ui::layout_components::Row;
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::env::{Direction, Message, RootEnv};
use craft_ui::runtime::windows::ResizeEdge;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Modifiers, PointerButton, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const STRIP: f32 = 20.0;
const MIN: f32 = 60.0;
const ROOM: f32 = 400.0;

fn open(min: f32) -> GroupSize {
    GroupSize::new(min)
}

fn sum(heights: &[f32]) -> f32 {
    heights.iter().sum()
}

#[trial]
fn default_heights_give_way_to_the_group_that_fills_before_it_gets_less() {
    let mut roomy = open(MIN);
    roomy.content = Some(DockHeights::new(250.0).compact(100.0));
    let mut filling = open(MIN);
    filling.content = Some(DockHeights::new(0.0).fill(200.0));
    let heights = group_heights(&[roomy, filling], STRIP, ROOM);
    assert_eq!(heights[1], 200.0, "the filling group gets its fill height");
    assert_eq!(heights[0], ROOM - 200.0, "the other group gave way from its default of 250");
    assert!(sum(&heights) <= ROOM, "the groups fit the room");
}

#[trial]
fn only_the_last_open_group_fills_the_column() {
    let asks = || {
        let mut group = open(MIN);
        group.content = Some(DockHeights::new(100.0).compact(80.0).fill(150.0));
        group
    };
    let mut minimized = asks();
    minimized.minimized = true;
    let heights = group_heights(&[asks(), asks(), minimized], STRIP, ROOM);
    assert_eq!(heights[0], 100.0, "an earlier group keeps its default although it asks for a fill");
    assert!(heights[1] > heights[0], "the last open group takes the rest");
    assert_eq!(sum(&heights), ROOM, "the column is filled");
}

/// A group stays within its most height while another open group can take the room: the groups that share the room split
/// what it leaves, then the groups at their default height grow, then those with a saved height. Where every open group
/// is at its most height the last one fills the column. A most height under the minimum counts as the minimum, and one
/// that is not a number as none.
#[trial]
fn a_group_stays_within_its_most_height_while_another_can_take_the_room() {
    let capped = |most: f32| {
        let mut group = open(MIN);
        group.most = Some(most);
        group
    };
    let saved = |height: f32, mut group: GroupSize| {
        group.saved = Some(height);
        group
    };
    let asks = |heights: DockHeights, mut group: GroupSize| {
        group.content = Some(heights);
        group
    };
    let mut minimized = capped(100.0);
    minimized.minimized = true;
    let roomy = DockHeights::new(250.0).compact(100.0);
    let fitting = DockHeights::new(140.0).compact(100.0);
    let cases: [(&str, Vec<GroupSize>, f32, Vec<f32>); 19] = [
        ("alone", vec![capped(100.0)], ROOM, vec![ROOM]),
        ("a default height that is not a number", vec![asks(DockHeights::new(f32::NAN), open(MIN)), open(MIN)], ROOM, vec![MIN, ROOM - MIN]),
        (
            "the nearest of two saved heights grows",
            vec![saved(110.0, open(MIN)), saved(110.0, open(MIN)), capped(100.0)],
            ROOM,
            vec![110.0, 190.0, 100.0],
        ),
        ("less room than the minimums", vec![capped(100.0), capped(400.0)], 80.0, vec![MIN, MIN]),
        (
            "the nearest of two default heights grows",
            vec![asks(DockHeights::new(110.0), open(MIN)), asks(DockHeights::new(110.0), open(MIN)), capped(100.0)],
            ROOM,
            vec![110.0, 190.0, 100.0],
        ),
        ("both at their most heights", vec![capped(100.0), capped(400.0)], 500.0, vec![100.0, 400.0]),
        ("the lower one is last", vec![capped(400.0), capped(100.0)], 500.0, vec![400.0, 100.0]),
        ("less room", vec![capped(100.0), capped(400.0)], ROOM, vec![100.0, 300.0]),
        ("an even share under both", vec![capped(100.0), capped(400.0)], 150.0, vec![75.0, 75.0]),
        ("more room than both take", vec![capped(100.0), capped(100.0)], ROOM, vec![100.0, 300.0]),
        ("beside a tall minimum", vec![capped(100.0), open(300.0), open(MIN)], 520.0, vec![100.0, 300.0, 120.0]),
        ("a default height grows", vec![asks(DockHeights::new(150.0), open(MIN)), capped(100.0)], ROOM, vec![300.0, 100.0]),
        (
            "a default height grows before a saved one",
            vec![asks(DockHeights::new(110.0), capped(120.0)), saved(80.0, open(MIN)), capped(100.0)],
            ROOM,
            vec![120.0, 180.0, 100.0],
        ),
        ("a saved height over the most height", vec![saved(300.0, capped(100.0)), open(MIN)], ROOM, vec![100.0, 300.0]),
        ("a default height over the most height", vec![asks(roomy, capped(150.0)), open(MIN)], ROOM, vec![150.0, 250.0]),
        // The last group asks for its most height, not for its fill height, so the others keep their default heights.
        (
            "a fill height over the most height",
            vec![asks(fitting, open(MIN)), asks(fitting, open(MIN)), asks(roomy.fill(200.0), capped(120.0))],
            ROOM,
            vec![140.0, 140.0, 120.0],
        ),
        ("a most height under the minimum", vec![capped(10.0), open(MIN)], ROOM, vec![MIN, ROOM - MIN]),
        ("a most height that is not a number", vec![capped(f32::NAN), open(MIN)], ROOM, vec![200.0, 200.0]),
        ("under a minimized group", vec![minimized, capped(100.0), open(MIN)], ROOM, vec![STRIP, 100.0, 280.0]),
    ];
    for (name, groups, room, expected) in cases {
        let heights = group_heights(&groups, STRIP, room);
        let near = heights.len() == expected.len() && heights.iter().zip(&expected).all(|(got, height)| (got - height).abs() < 0.01);
        assert!(near, "{name}: the heights are {expected:?}: {heights:?}");
    }
}

/// Canvas 1 beside an end dock: column A holds panel 2 (200 to 400 wide), column B panel 3 (at least 150), and
/// column C, iconic, panel 4.
fn end_dock_layout() -> Layout<u32> {
    let mut iconic = Column::new(vec![Group::new(vec![4], 0)]).with_width(300.0);
    iconic.iconic = true;
    let columns =
        vec![Column::new(vec![Group::new(vec![2], 0)]).with_width(250.0), Column::new(vec![Group::new(vec![3], 0)]).with_width(250.0), iconic];
    Layout::new(Some(Node::split(Axis::X, SplitSize::Ratio(0.7), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, columns))), Vec::new())
}

fn spec(panel: &u32) -> PanelSpec {
    let limits = match panel {
        2 => SizeLimits::new(Vec2::new(200.0, 0.0), Vec2::new(400.0, 10_000.0)),
        3 => SizeLimits::at_least(Vec2::new(150.0, 0.0)),
        _ => SizeLimits::default(),
    };
    PanelSpec::new("Panel").limits(limits)
}

fn end_columns(layout: &Layout<u32>) -> Vec<Column<u32>> {
    let path = layout.dock_path(DockEdge::End).expect("the layout has an end dock");
    match node_at(layout.root.as_ref().unwrap(), &path) {
        Some(Node::Dock { columns, .. }) => columns.clone(),
        other => panic!("{other:?}"),
    }
}

#[trial]
fn a_dock_sides_total_width_scales_its_columns_within_their_bounds() {
    let sizes = super::sizes(4.0, 100.0, STRIP);
    let spec: &dyn Fn(&u32) -> PanelSpec = &spec;
    let mut live = Workspace::new(end_dock_layout());
    let widths = |live: &Workspace<u32>| end_columns(live.layout()).iter().map(|column| sizes.width(column, spec)).collect::<Vec<f32>>();
    let within = |live: &Workspace<u32>| {
        end_columns(live.layout()).iter().zip(widths(live)).all(|(column, width)| {
            let (lo, hi) = sizes.shown_bounds(column, spec);
            (lo - 0.01..=hi + 0.01).contains(&width)
        })
    };
    let start = widths(&live);

    for total in [sum(&start) + 120.0, sum(&start) - 60.0] {
        let actions = sizes.resize_side(live.layout(), DockEdge::End, spec, total);
        live.apply_all(actions, true, |_| Permissions::ALL).expect("resizing works while the workspace is locked");
        assert!((sum(&widths(&live)) - total).abs() < 0.5, "the columns add up to {total}: {:?}", widths(&live));
        assert!(within(&live), "every column stays within its bounds: {:?}", widths(&live));
    }

    let actions = sizes.resize_side(live.layout(), DockEdge::End, spec, 10.0);
    live.apply_all(actions, false, |_| Permissions::ALL).unwrap();
    let least: f32 = end_columns(live.layout()).iter().map(|column| sizes.shown_bounds(column, spec).0).sum();
    assert!((sum(&widths(&live)) - least).abs() < 0.5, "a total below the bounds stops at their sum");
    let iconic = &end_columns(live.layout())[2];
    assert_eq!(iconic.width, Some(300.0), "an iconic column keeps the width it expands to");
    assert!(sizes.resize_side(live.layout(), DockEdge::End, spec, least).is_empty(), "the width it has asks for nothing");
    assert!(sizes.resize_side(live.layout(), DockEdge::Start, spec, 500.0).is_empty(), "a side without a dock asks for nothing");
}

/// The panel that lays its content in a grid, as a toolbar does.
const TOOLS: u32 = 5;

fn grid() -> DockGrid {
    DockGrid::new(40.0, 32.0, 6)
}

/// A stepped column keeps its width, which only its steps set, while the side's other columns scale; a width that
/// its edge is dragged to takes the most whole steps that fit it.
#[trial]
fn a_stepped_column_keeps_its_width_while_the_others_scale() {
    let sizes = super::sizes(4.0, 100.0, STRIP);
    let with_tools = |panel: &u32| if *panel == TOOLS { PanelSpec::new("Tools").grid(grid()) } else { spec(panel) };
    let spec: &dyn Fn(&u32) -> PanelSpec = &with_tools;
    let columns = vec![Column::new(vec![Group::new(vec![2], 0)]).with_width(250.0), Column::new(vec![Group::new(vec![TOOLS], 0)]).with_steps(2)];
    let root = Node::split(Axis::X, SplitSize::Ratio(0.7), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, columns));
    let mut live = Workspace::new(Layout::new(Some(root), Vec::new()));
    let widths = |live: &Workspace<u32>| end_columns(live.layout()).iter().map(|column| sizes.width(column, spec)).collect::<Vec<f32>>();
    let before = widths(&live);
    assert_eq!(before[1], grid().width(2), "a stepped column is as wide as its steps");
    let actions = sizes.resize_side(live.layout(), DockEdge::End, spec, sum(&before) + 80.0);
    let touches_tools = |action: &Action<u32>| matches!(action, Action::ResizeColumn { panel: TOOLS, .. } | Action::SetColumnSteps { .. });
    assert!(!actions.iter().any(touches_tools), "the side's width leaves the stepped column alone: {actions:?}");
    live.apply_all(actions, false, |_| Permissions::ALL).expect("the side resizes");
    let after = widths(&live);
    assert_eq!(after[1], before[1], "the stepped column keeps its width");
    assert!(after[0] > before[0], "the other column took the room: {after:?}");

    let grid = grid();
    assert_eq!(grid.steps_within(grid.width(3) - 1.0), 2, "a width short of three steps takes two");
    assert_eq!(grid.steps_within(grid.width(3)), 3, "the width of three steps takes three");
    assert_eq!(grid.steps_within(0.0), 1, "a column keeps one step");
    assert_eq!(grid.steps_within(f32::MAX), grid.most, "no more steps than the grid has columns");
}

/// A tool rail's grid is sized by the dock's own style: a column of two rail steps is a rail button and its padding
/// plus one more button and gap wide, and the side's width leaves it alone.
#[trial]
fn a_rail_column_steps_in_the_docks_rail_cells() {
    let sizes = super::sizes(4.0, 100.0, STRIP);
    let with_rail = |panel: &u32| if *panel == TOOLS { PanelSpec::new("Tools").grid(DockGrid::rail(6)) } else { spec(panel) };
    let spec: &dyn Fn(&u32) -> PanelSpec = &with_rail;
    let columns = vec![Column::new(vec![Group::new(vec![2], 0)]).with_width(250.0), Column::new(vec![Group::new(vec![TOOLS], 0)]).with_steps(2)];
    let root = Node::split(Axis::X, SplitSize::Ratio(0.7), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, columns));
    let live = Workspace::new(Layout::new(Some(root), Vec::new()));
    let rail = end_columns(live.layout())[1].clone();
    assert_eq!(sizes.width(&rail, spec), sizes.rail_first + sizes.rail_step, "two rail steps in the dock's sizes");
    let actions = sizes.resize_side(live.layout(), DockEdge::End, spec, sum(&[250.0, sizes.rail_first + sizes.rail_step]) + 80.0);
    let touches_tools = |action: &Action<u32>| matches!(action, Action::ResizeColumn { panel: TOOLS, .. } | Action::SetColumnSteps { .. });
    assert!(!actions.is_empty() && !actions.iter().any(touches_tools), "the side's width leaves the rail column alone: {actions:?}");
}

/// A toolbar: a panel whose two lines of content lay out in a grid and never collapse.
#[derive(PlainData)]
struct Tools;

impl PanelSpecs<u32> for Tools {
    fn spec(&self, panel: &u32) -> PanelSpec {
        if *panel == TOOLS { PanelSpec::new("Tools").grid(grid()) } else { PanelSpec::new("Canvas") }
    }

    fn permissions(&self, panel: &u32) -> Permissions {
        if *panel == TOOLS { Permissions::ALL.collapses(false) } else { Permissions::ALL }
    }
}

impl DockPanels<u32> for Tools {
    fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if *panel == TOOLS {
            Text::new("One").show(ui);
            Text::new("Two").show(ui);
        }
    }
}

/// A docked stepped column takes the dock's height, as the references' docked toolbar keeps its surface down to the
/// dock's foot (photocraft#16461), and the dock's divider beside it is the tight gap, as thin as the references'; the
/// double arrow of a column that does not collapse switches it between one and two steps, and is named for the steps
/// it switches to.
#[trial]
fn a_docked_stepped_column_takes_the_docks_height_and_its_double_arrow_switches_one_and_two_steps() {
    let dock = Node::dock(DockEdge::Start, vec![Column::new(vec![Group::new(vec![TOOLS], 0)]).with_steps(1)]);
    let root = Node::split(Axis::X, SplitSize::FixedFirst(120.0), dock, Node::tabs(vec![1], 0));
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let placed: Rc<RefCell<Vec<(u32, Rect)>>> = Rc::default();
    let gaps: Rc<RefCell<Option<(f32, f32)>>> = Rc::default();
    let (held, seen, specs, gaps_seen) = (Rc::clone(&workspace), Rc::clone(&placed), Tracked::new(Tools), Rc::clone(&gaps));
    let mut fixture = Fixture::new(move |ui| {
        let tight = craft_ui::runtime::env::Env::of(ui).tokens.space.gap.tight;
        *gaps_seen.borrow_mut() = Some((DockSizes::of_scope(ui).gap, tight));
        let mut workspace = held.borrow().clone();
        let out = DockArea::new("Stepped dock", Bind::bound(&mut workspace), &specs, &mut Tools, DockConfig::default()).show(ui);
        *held.borrow_mut() = workspace;
        *seen.borrow_mut() = out.columns;
    });
    fixture.settle();
    let tools = placed.borrow().iter().find(|(panel, _)| *panel == TOOLS).map(|(_, rect)| *rect).expect("the stepped column shows");
    let canvas =
        fixture.by_role(Role::TAB_PANEL).into_iter().map(|group| group.rect).find(|rect| !tools.contains_rect(*rect)).expect("the canvas shows");
    assert!(
        (tools.bottom() - canvas.bottom()).abs() <= 1.0,
        "the column reaches the dock's foot, as the canvas beside it: {tools:?}, canvas {canvas:?}"
    );
    let (gap, tight) = gaps.borrow().expect("the dock showed");
    assert_eq!(gap, tight, "the dock's dividers are the tight gap");

    let steps = |workspace: &Workspace<u32>| match &workspace.layout().root {
        Some(Node::Split { first, .. }) => match first.as_ref() {
            Node::Dock { columns, .. } => columns[0].steps,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    for (name, expected) in [("Show in two columns", 2), ("Show in one column", 1)] {
        let tree = fixture.tree();
        let arrow = fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .find(|button| craft_ui::testing::access::name(tree, button.node) == Some(name))
            .expect("the column bar shows its double arrow, named for the steps it switches to");
        fixture.click(&arrow).settle();
        assert_eq!(steps(&workspace.borrow()), Some(expected), "the double arrow switches the steps");
    }
}

/// The steps of a column are its width, so a locked dock that holds its sizes shows no arrow that switches them.
#[trial]
fn a_lock_that_holds_sizes_leaves_a_stepped_column_no_arrow() {
    let arrow = |holds: bool| {
        let dock = Node::dock(DockEdge::Start, vec![Column::new(vec![Group::new(vec![TOOLS], 0)]).with_steps(1)]);
        let root = Node::split(Axis::X, SplitSize::FixedFirst(120.0), dock, Node::tabs(vec![1], 0));
        let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
        let specs = Tracked::new(Tools);
        let mut fixture = Fixture::new(move |ui| {
            let config = DockConfig::default().lock_holds_sizes(holds);
            DockArea::new("Stepped dock", Bind::bound(&mut workspace), &specs, &mut Tools, config).locked().show(ui);
        });
        fixture.settle();
        let names = |button: craft_ui::testing::Target| craft_ui::testing::access::name(fixture.tree(), button.node).map(str::to_owned);
        fixture.by_role(Role::BUTTON).into_iter().filter_map(names).any(|name| name == "Show in two columns")
    };
    assert!(arrow(false), "a lock that lets the dock resize keeps the arrow");
    assert!(!arrow(true), "a lock that holds the sizes takes it away");
}

/// A dock area showing only a floating window at `at` with the toolbar in a column of one step.
fn floating_tools(at: Rect) -> (Fixture, Rc<RefCell<Arc<Workspace<u32>>>>) {
    let window = Floating::new(100, Column::new(vec![Group::new(vec![TOOLS], 0)]).with_steps(1), at);
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(None, vec![window])))));
    let (held, specs) = (Rc::clone(&workspace), Tracked::new(Tools));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        DockArea::new("Floating tools", Bind::bound(&mut workspace), &specs, &mut Tools, DockConfig::default()).show(ui);
        *held.borrow_mut() = workspace;
    });
    fixture.settle();
    (fixture, workspace)
}

/// The rect of the floating toolbar's group.
fn shown_tools(fixture: &Fixture) -> Rect {
    fixture.by_role(Role::TAB_PANEL).first().map(|group| group.rect).expect("the window shows its group")
}

/// A floating stepped window keeps the edge opposite the grip a drag holds: a drag of its left edge widens it in
/// whole steps to the left with its right edge where it was, and a drag of its top edge keeps its bottom edge.
#[trial]
fn a_floating_stepped_windows_left_and_top_edge_drags_keep_the_opposite_edge() {
    let at = Rect::from_min_size(Pos2::new(200.0, 80.0), Vec2::new(100.0, 100.0));
    let (mut fixture, workspace) = floating_tools(at);
    let before = shown_tools(&fixture);
    // The left grip straddles the window's left edge, which is its rect's.
    fixture.drag_at(Pos2::new(at.left(), before.center().y), Vec2::new(-1.5 * (grid().width(2) - grid().width(1)), 0.0)).settle();
    let after = shown_tools(&fixture);
    let steps = workspace.borrow().layout().floating[0].column.steps;
    assert!(steps.is_some_and(|steps| steps > 1), "the drag widened the window by whole steps: {steps:?}");
    assert!((after.right() - before.right()).abs() <= 1.5, "the right edge stays: {before:?}, then {after:?}");
    assert!(after.left() < before.left(), "the window grew to the left: {before:?}, then {after:?}");

    // Raised by its top edge, the content still fits one step: the window keeps its size and its bottom edge.
    let (mut fixture, _) = floating_tools(at);
    let before = shown_tools(&fixture);
    fixture.drag_at(Pos2::new(before.center().x, at.top()), Vec2::new(0.0, -30.0)).settle();
    let after = shown_tools(&fixture);
    assert!((after.bottom() - before.bottom()).abs() <= 1.5, "the bottom edge stays: {before:?}, then {after:?}");
}

/// Two side panels in one group, named and with a line of content each.
#[derive(PlainData)]
struct Sides;

impl PanelSpecs<u32> for Sides {
    fn spec(&self, panel: &u32) -> PanelSpec {
        PanelSpec::new(match panel {
            10 => "Alpha",
            11 => "Beta",
            _ => "Canvas",
        })
    }
}

impl DockPanels<u32> for Sides {
    fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        match panel {
            10 => Text::new("Alpha body").show(ui),
            11 => Text::new("Beta body").show(ui),
            _ => return,
        };
    }
}

#[derive(PlainData)]
struct RailWithFooter;

impl PanelSpecs<u32> for RailWithFooter {
    fn spec(&self, panel: &u32) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}"))
    }
}

impl DockPanels<u32> for RailWithFooter {
    fn body(&mut self, _: &u32, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn rail_footer(&mut self, _: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        Text::new("Rail controls").show(ui);
        Text::new("More controls").show(ui);
    }
}

/// A rail's host controls stay below its overflowing icons and travel with the dock side.
#[trial]
fn rail_footer_stays_clear_of_icons_on_either_dock_side() {
    for edge in [DockEdge::Start, DockEdge::End] {
        let side = Column::new(vec![Group::new((10..30).collect(), 0)]).with_iconic(true);
        let dock = Node::dock(edge, vec![side]);
        let root = if edge == DockEdge::Start {
            Node::split(Axis::X, SplitSize::Ratio(0.4), dock, Node::tabs(vec![1], 0))
        } else {
            Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), dock)
        };
        let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
        let (held, specs) = (Rc::clone(&workspace), Tracked::new(RailWithFooter));
        let actions = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&actions);
        let mut fixture = Fixture::new(move |ui| {
            let mut workspace = Arc::clone(&held.borrow());
            let config = DockConfig::default().iconic_mode(IconicMode::Rail);
            let out = DockArea::new("Rail dock", Bind::given(Arc::clone(&workspace)), &specs, &mut RailWithFooter, config).rail_footer(10).show(ui);
            for action in out.actions {
                drop(Arc::make_mut(&mut workspace).apply(action.clone(), false, |_| Permissions::ALL));
                seen.borrow_mut().push(action);
            }
            *held.borrow_mut() = workspace;
        });
        fixture.room(Vec2::new(900.0, 300.0)).settle();
        let footer = fixture.by_label("Rail controls").expect("the rail shows its host controls").rect;
        let more = fixture.by_label("More controls").expect("the rail shows the remaining controls").rect;
        let first = fixture.by_label("Panel 10").expect("the first rail icon shows").rect;
        assert!(first.bottom() <= footer.top(), "icons stay above the fixed controls");
        assert!(footer.bottom() <= more.top(), "the host controls form a column");
        assert!((first.center().x - footer.center().x).abs() < footer.width(), "controls share the rail's side");
        assert!(footer.bottom() <= 300.0, "the controls stay inside the window");
        fixture.frame(vec![pointer::moved(first.center())]);
        for _ in 0..12 {
            fixture.frame(vec![pointer::wheel(-200.0)]);
        }
        fixture.settle();
        let after = fixture.by_label("Rail controls").expect("the controls remain visible").rect;
        let last = fixture.by_label("Panel 29").expect("the last rail icon shows").rect;
        assert!((after.top() - footer.top()).abs() < 1.0, "the controls stay fixed while the icons scroll");
        assert!(last.bottom() <= after.top() && last.top() >= 0.0, "scrolling brings the last icon above the controls: {last:?}, {after:?}");
        let last = fixture.by_label("Panel 29").expect("the last icon can be clicked");
        fixture.click(&last).settle();
        assert!(
            actions.borrow().iter().any(|action| matches!(action, Action::Activate { panel: 29, .. })),
            "the scrolled icon still activates its panel"
        );
        let expanded = fixture.by_label("Rail controls").expect("the controls remain on the expanded rail").rect;
        assert!((expanded.center().x - footer.center().x).abs() < footer.width(), "the controls stay at the same dock edge when expanded");
    }
}

/// Named panels whose bodies name them too.
#[derive(PlainData)]
struct NamedBodies;

impl PanelSpecs<u32> for NamedBodies {
    fn spec(&self, panel: &u32) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}"))
    }
}

impl DockPanels<u32> for NamedBodies {
    fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        Text::new(format!("Body {panel}")).show(ui);
    }
}

/// An iconic column without host controls scrolls its icons when they are taller than the window, so the last
/// group's icons can be reached and still open their flyouts.
#[trial]
fn icons_taller_than_the_column_scroll_into_reach() {
    let groups = (0..9).map(|at| Group::new((10 + at * 3..13 + at * 3).collect(), 0)).collect();
    let side = Column::new(groups).with_iconic(true);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, vec![side]));
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let (held, specs) = (Rc::clone(&workspace), Tracked::new(NamedBodies));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = Arc::clone(&held.borrow());
        let out = DockArea::new("Icon dock", Bind::given(Arc::clone(&workspace)), &specs, &mut NamedBodies, DockConfig::default()).show(ui);
        for action in out.actions {
            drop(Arc::make_mut(&mut workspace).apply(action, false, |_| Permissions::ALL));
        }
        *held.borrow_mut() = workspace;
    });
    fixture.room(Vec2::new(900.0, 300.0)).settle();
    let first = fixture.by_label("Panel 10").expect("the first icon shows").rect;
    let hidden = fixture.by_label("Panel 36").map(|node| node.rect);
    assert!(hidden.is_none_or(|rect| rect.top() >= 300.0), "the last icon starts below the window: {hidden:?}");
    fixture.frame(vec![pointer::moved(first.center())]);
    for _ in 0..12 {
        fixture.frame(vec![pointer::wheel(-200.0)]);
    }
    fixture.settle();
    let last = fixture.by_label("Panel 36").expect("the last icon shows after scrolling").rect;
    assert!(last.top() >= 0.0 && last.bottom() <= 300.0, "scrolling brings the last icon inside the window: {last:?}");
    let last = fixture.by_label("Panel 36").expect("the last icon can be clicked");
    fixture.click(&last).settle();
    assert!(fixture.by_label("Body 36").is_some(), "the scrolled icon opens its panel's flyout");
}

/// Named panels at least 120 points tall, whose bodies name them too.
#[derive(PlainData)]
struct TallBodies;

impl PanelSpecs<u32> for TallBodies {
    fn spec(&self, panel: &u32) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}")).limits(SizeLimits::at_least(Vec2::new(0.0, 120.0)))
    }
}

impl DockPanels<u32> for TallBodies {
    fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        Text::new(format!("Body {panel}")).show(ui);
    }
}

/// An expanded column whose groups' least heights are taller than the window scrolls its groups: each group keeps
/// its least height, and the wheel brings the last group's body into the window.
#[trial]
fn groups_taller_than_the_column_scroll_into_reach() {
    let groups = (10..16).map(|panel| Group::new(vec![panel], 0)).collect();
    let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, vec![Column::new(groups)]));
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let (held, specs) = (Rc::clone(&workspace), Tracked::new(TallBodies));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = Arc::clone(&held.borrow());
        let out = DockArea::new("Group dock", Bind::given(Arc::clone(&workspace)), &specs, &mut TallBodies, DockConfig::default()).show(ui);
        for action in out.actions {
            drop(Arc::make_mut(&mut workspace).apply(action, false, |_| Permissions::ALL));
        }
        *held.borrow_mut() = workspace;
    });
    fixture.room(Vec2::new(900.0, 300.0)).settle();
    let (first, second) = (fixture.by_label("Panel 10").expect("the first tab shows").rect, fixture.by_label("Panel 11").map(|node| node.rect));
    let second = second.expect("the second tab shows");
    assert!(second.top() - first.top() >= 120.0, "the first group keeps its least height: {first:?} then {second:?}");
    let hidden = fixture.by_label("Body 15").map(|node| node.rect);
    assert!(hidden.is_none_or(|rect| rect.top() >= 300.0), "the last group starts below the window: {hidden:?}");
    let body = fixture.by_label("Body 10").expect("the first body shows").rect;
    fixture.frame(vec![pointer::moved(body.center())]);
    for _ in 0..12 {
        fixture.frame(vec![pointer::wheel(-200.0)]);
    }
    fixture.settle();
    let last = fixture.by_label("Body 15").expect("the last body shows after scrolling").rect;
    assert!(last.top() >= 0.0 && last.bottom() <= 300.0, "scrolling brings the last group's body inside the window: {last:?}");
}

#[trial]
fn clicking_a_tab_in_an_open_flyout_switches_the_bound_panel_and_its_body() {
    let side = Column::new(vec![Group::new(vec![10, 11], 0)]).with_iconic(true);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, vec![side]));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let specs = Tracked::new(Sides);
    let opened = Rc::new(Cell::new(Some(10)));
    let held = Rc::clone(&opened);
    let mut fixture = Fixture::new(move |ui| {
        let mut panel = held.get();
        let out = DockArea::new("Flyout dock", Bind::given(Arc::clone(&workspace)), &specs, &mut Sides, DockConfig::default())
            .flyout(Bind::bound(&mut panel))
            .show(ui);
        held.set(panel);
        for action in out.actions {
            drop(Arc::make_mut(&mut workspace).apply(action, false, |_: &u32| Permissions::ALL));
        }
    });
    fixture.room(Vec2::new(900.0, 500.0)).settle();
    let tab = fixture
        .by_role(Role::TAB)
        .into_iter()
        .find(|tab| craft_ui::testing::access::name(fixture.tree(), tab.node) == Some("Beta"))
        .expect("the neighboring tab is visible")
        .rect;
    fixture.click_at(tab.center()).settle();
    assert_eq!(opened.get(), Some(11));
    assert!(fixture.by_label("Beta body").is_some());
}

/// With the rail mode, a click on an icon expands its column with that panel in front, and the icons stay beside
/// it, between the panel and the window edge; a click on another icon switches the panel, and a click on the icon of
/// the panel in front collapses the column again.
#[trial]
fn rail_icons_stay_beside_the_expanded_column_and_the_open_panels_icon_collapses_it() {
    let side = Column::new(vec![Group::new(vec![10, 11], 0)]).with_iconic(true);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, vec![side]));
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let (held, specs) = (Rc::clone(&workspace), Tracked::new(Sides));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = Arc::clone(&held.borrow());
        let config = DockConfig::default().iconic_mode(IconicMode::Rail);
        let out = DockArea::new("Rail dock", Bind::given(Arc::clone(&workspace)), &specs, &mut Sides, config).show(ui);
        for action in out.actions {
            drop(Arc::make_mut(&mut workspace).apply(action, false, |_: &u32| Permissions::ALL));
        }
        *held.borrow_mut() = workspace;
    });
    fixture.room(Vec2::new(900.0, 500.0)).settle();
    let icon = |fixture: &Fixture, name: &str| {
        let tree = fixture.tree();
        fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .find(|button| craft_ui::testing::access::name(tree, button.node) == Some(name))
            .unwrap_or_else(|| panic!("the rail shows the {name} icon"))
    };
    let iconic = || end_columns(workspace.borrow().layout())[0].iconic;
    let shown = |fixture: &Fixture, text: &str| fixture.texts().iter().any(|run| run.text == text);

    let beta = icon(&fixture, "Beta");
    fixture.click(&beta).settle();
    assert!(!iconic(), "a click on an icon expands the column");
    assert!(shown(&fixture, "Beta body") && !shown(&fixture, "Alpha body"), "the clicked panel is in front");
    let (beta, body) = (icon(&fixture, "Beta"), fixture.by_label("Beta body").expect("the panel's content").rect);
    assert!(body.right() <= beta.rect.left(), "the icons stay beside the panel, at the window edge: {body:?}, icon {:?}", beta.rect);

    let alpha = icon(&fixture, "Alpha");
    fixture.click(&alpha).settle();
    assert!(!iconic() && shown(&fixture, "Alpha body") && !shown(&fixture, "Beta body"), "another icon switches the panel in front");

    let alpha = icon(&fixture, "Alpha");
    fixture.click(&alpha).settle();
    assert!(iconic(), "the icon of the panel in front collapses the column");
    assert!(!shown(&fixture, "Alpha body"), "and its panel no longer shows");
}

/// An icon dragged out of a docked column collapsed to icons and released outside the dock area: from a column that
/// keeps other panels it floats expanded, its title row's middle at the pointer and no edge kept; from a column of its
/// own panel alone it floats collapsed at the edge nearer its strip.
#[trial]
fn an_icon_dragged_out_of_a_collapsed_column_floats_expanded_unless_it_is_the_whole_column() {
    for groups in [vec![Group::new(vec![10], 0), Group::new(vec![11], 0)], vec![Group::new(vec![10], 0)]] {
        let whole = groups.len() == 1;
        let side = Column::new(groups).with_iconic(true);
        let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, vec![side]));
        let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
        let (held, specs) = (Rc::clone(&workspace), Tracked::new(Sides));
        let mut fixture = Fixture::new(move |ui| {
            let mut workspace = Arc::clone(&held.borrow());
            let out = DockArea::new("Icon drag dock", Bind::given(Arc::clone(&workspace)), &specs, &mut Sides, DockConfig::default()).show(ui);
            for action in out.actions {
                drop(Arc::make_mut(&mut workspace).apply(action, false, |_: &u32| Permissions::ALL));
            }
            *held.borrow_mut() = workspace;
        });
        fixture.room(Vec2::new(900.0, 500.0)).settle();
        let tree = fixture.tree();
        let alpha = fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .find(|button| craft_ui::testing::access::name(tree, button.node) == Some("Alpha"))
            .expect("the column shows the Alpha icon")
            .rect;
        // Released over the canvas with the key that floats.
        let outside = Pos2::new(300.0, 250.0);
        fixture.frame(vec![pointer::moved(alpha.center())]).frame(vec![pointer::press(alpha.center())]);
        for step in 1..=4 {
            fixture.frame(vec![pointer::moved(alpha.center() + (outside - alpha.center()) * (step as f32 / 4.0))]);
        }
        fixture.hold(Modifiers::COMMAND);
        fixture.frame(vec![pointer::moved(outside)]).frame_held(vec![pointer::release(outside)]);
        fixture.hold(Modifiers::NONE);
        fixture.settle();
        let layout = workspace.borrow().layout().clone();
        let window = layout.floating.iter().find(|window| window.contains(&10)).unwrap_or_else(|| panic!("Alpha floats: {layout:?}"));
        assert_eq!(window.column.iconic, whole, "whole column {whole}: {window:?}");
        if whole {
            assert!(window.edge.is_some(), "the collapsed window keeps to an edge: {window:?}");
        } else {
            assert_eq!(window.edge, None, "the expanded window keeps no edge: {window:?}");
            assert!((window.rect.center().x - outside.x).abs() <= 1.0, "its title row's middle is at the pointer: {window:?}, {outside:?}");
            assert!(end_columns(&layout)[0].iconic, "the column it left stays collapsed");
        }
    }
}

/// How tall the flyout of [`UnderWindow`]'s Alpha group measures.
const FLYOUT_HEIGHT: f32 = 300.0;

/// The frames a flyout closed in a pass still shows its group over: its 150 ms `motion.open` exit fade at 1/60 s, which
/// is nine, and a few to spare. A `settle` runs four.
const FLYOUT_FADE_FRAMES: usize = 12;

/// Panels for a docked flyout under a floating window: Alpha's group, in the flyout, is a view that measures
/// [`FLYOUT_HEIGHT`] and records the rect it shows in, this pass; Beta, in the window, shows a button that counts its
/// clicks.
struct UnderWindow {
    flyout: Rc<Cell<Option<Rect>>>,
    clicks: Rc<Cell<u32>>,
}

impl DockPanels<u32> for UnderWindow {
    fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if *panel == 11 {
            self.clicks.set(self.clicks.get() + Button::new("Beta button").show(ui).clicks);
        }
    }

    fn group_view(&mut self, panels: &[u32], _: usize, _: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        if !panels.contains(&10) {
            return None;
        }
        Some(match at {
            GroupAt::Measure(_) => FLYOUT_HEIGHT,
            GroupAt::Show(rect) => {
                self.flyout.set(Some(rect));
                rect.height()
            }
        })
    }
}

/// A start dock whose column, collapsed to icons, holds Alpha, beside the canvas, and a floating window holding Beta
/// at `window`.
fn flyout_dock(window: Option<Rect>) -> Arc<Workspace<u32>> {
    let side = Column::new(vec![Group::new(vec![10], 0)]).with_iconic(true);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.4), Node::dock(DockEdge::Start, vec![side]), Node::tabs(vec![1], 0));
    let windows = window.map(|at| Floating::new(100, Column::new(vec![Group::new(vec![11], 0)]), at)).into_iter().collect();
    Arc::new(Workspace::new(Layout::new(Some(root), windows)))
}

/// The rect of the floating window of [`flyout_dock`] over the flyout at `flyout`: it starts 40 points inside the
/// flyout, so the window's button lies over it, and it reaches past the flyout's foot; at the flyout's own width, the
/// dock's column, its end edge meets the flyout's, so the window's foot alone lies clear of the flyout.
fn window_over(flyout: Rect) -> Rect {
    Rect::from_min_size(flyout.min + Vec2::new(40.0, 30.0), Vec2::new(300.0, 360.0))
}

/// A collapsed column's flyout stands among the floating windows, for every app, in the order egui keeps for them: a
/// flyout opened after a window is drawn over it and takes the presses where they overlap, and a press on the window
/// then brings the window back in front of the flyout. The flyout stays open throughout, and its own presses raise it.
#[trial]
fn a_flyout_stands_among_the_floating_windows_in_their_order() {
    let workspace = Rc::new(RefCell::new(flyout_dock(None)));
    let (flyout, clicks) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(0)));
    let mut panels = UnderWindow { flyout: Rc::clone(&flyout), clicks: Rc::clone(&clicks) };
    let (held, specs, pass_rect) = (Rc::clone(&workspace), Tracked::new(Sides), Rc::clone(&flyout));
    let mut fixture = Fixture::new(move |ui| {
        // The cell holds this pass's flyout rect, so a flyout that does not show reads as `None`.
        pass_rect.set(None);
        let config = DockConfig::default().native_windows(false);
        let shown = Bind::given(Arc::clone(&held.borrow()));
        DockArea::new("Flyout dock", shown, &specs, &mut panels, config).show(ui);
    });
    fixture.room(Vec2::new(900.0, 600.0)).settle();
    let icon = fixture.by_label("Alpha").expect("Alpha's icon").rect.center();
    fixture.click_at(icon).settle();
    let open = flyout.get().expect("Alpha's flyout shows its group");
    // The floating window shows over the flyout. It is raised as the newest layer while the flyout stands there; the
    // flyout is then closed and opened again, so it is the one opened after the window.
    let window = window_over(open);
    *workspace.borrow_mut() = flyout_dock(Some(window));
    fixture.settle();
    // The window is there and the flyout too; a point of the window's foot, below the flyout's foot, names the window's
    // layer. The flyout opens as wide as the dock's column, while the window starts 40 points inside it and is 300
    // wide, so the window's end edge meets the flyout's: of the window, only its foot lies clear of the flyout.
    let clear = Pos2::new(open.center().x, open.bottom() + 24.0);
    assert!(
        window.contains(clear) && !open.contains(clear),
        "the window's foot lies in the window and clear of the flyout: {clear:?} in {window:?}, clear of {open:?}"
    );
    let ctx = fixture.ctx().clone();
    let window_layer = ctx.layer_id_at(clear).expect("the floating window shows");
    let flyout_layer = ctx.layer_id_at(Pos2::new(open.left() + 8.0, open.center().y)).expect("the flyout shows beside the window");
    assert_ne!(flyout_layer, window_layer, "the flyout and the window are layers of their own: {flyout_layer:?}");

    // Closed and opened again, the flyout is the one opened after the window. A closed flyout keeps showing over the
    // frames of its exit fade, more than a settle runs, so the icon is clicked again once they have run.
    fixture.click_at(icon);
    for _ in 0..FLYOUT_FADE_FRAMES {
        if flyout.get().is_none() {
            break;
        }
        fixture.frame(Vec::new());
    }
    assert!(flyout.get().is_none(), "the icon of the open panel closes its flyout");
    fixture.click_at(icon).settle();
    let open = flyout.get().expect("the flyout is open again");
    let button = fixture.by_label("Beta button").expect("the floating window shows Beta's button").center();
    assert!(open.contains(button), "the window's button lies over the open flyout: {button:?} in {open:?}");
    assert_eq!(ctx.layer_id_at(button), Some(flyout_layer), "the flyout opened after the window is on top where they overlap");
    fixture.click_at(button).settle();
    assert_eq!(clicks.get(), 0, "and the press there does not reach the window's button");

    // A press on the window where the flyout does not reach raises the window, as a press raises any floating window.
    assert!(!open.contains(clear), "the window's foot lies clear of the reopened flyout: {clear:?} in {open:?}");
    fixture.frame(vec![pointer::moved(clear)]).frame(vec![pointer::press(clear)]).frame(vec![pointer::release(clear)]).settle();
    assert!(flyout.get().is_some(), "the flyout stays open: Auto-Collapse Iconic Panels is off");
    assert_eq!(ctx.layer_id_at(button), Some(window_layer), "the pressed window is in front of the flyout");
    fixture.click_at(button).settle();
    assert_eq!(clicks.get(), 1, "and a press at the button now reaches it");
}

/// A flyout closed and opened again while its exit fade runs is raised over the window the fade let in front of it. A
/// flyout stands in the floating windows' order, where egui raises a layer when it first shows and when it is pressed,
/// and it does neither for a layer that shows again while its area is still up.
#[trial]
fn a_flyout_opened_again_during_its_fade_is_above_the_window_over_it() {
    let workspace = Rc::new(RefCell::new(flyout_dock(None)));
    let flyout = Rc::new(Cell::new(None));
    let mut panels = UnderWindow { flyout: Rc::clone(&flyout), clicks: Rc::new(Cell::new(0)) };
    let (held, specs, pass_rect) = (Rc::clone(&workspace), Tracked::new(Sides), Rc::clone(&flyout));
    let mut fixture = Fixture::new(move |ui| {
        // The cell holds this pass's flyout rect, so a flyout that does not show reads as `None`.
        pass_rect.set(None);
        let config = DockConfig::default().native_windows(false);
        let shown = Bind::given(Arc::clone(&held.borrow()));
        DockArea::new("Flyout dock", shown, &specs, &mut panels, config).show(ui);
    });
    fixture.room(Vec2::new(900.0, 600.0)).settle();
    let icon = fixture.by_label("Alpha").expect("Alpha's icon").rect.center();
    fixture.click_at(icon).settle();
    let open = flyout.get().expect("Alpha's flyout shows its group");
    // A point of the flyout's own top that the floating window covers too.
    let tab = Pos2::new(open.left() + 60.0, open.top() + 40.0);
    let ctx = fixture.ctx().clone();
    let flyout_layer = ctx.layer_id_at(tab).expect("the flyout shows at its tab");

    // The floating window shows over the flyout, as the newest layer, so it is on top where they overlap.
    *workspace.borrow_mut() = flyout_dock(Some(window_over(open)));
    fixture.settle();
    let window_layer = ctx.layer_id_at(tab).expect("the window over the flyout shows");
    assert_ne!(window_layer, flyout_layer, "the window over the flyout is the layer on top at its tab");

    // Closed, the flyout fades out over the nine frames of its 150 ms fade at 1/60 s rather than at once.
    fixture.frame(vec![pointer::moved(icon)]).frame(vec![pointer::press(icon)]).frame(vec![pointer::release(icon)]);
    assert!(flyout.get().is_some(), "the closed flyout still shows while its exit fade runs");
    // Opened again in the fade, the flyout is the newer layer and takes the top back.
    fixture.frame(vec![pointer::moved(icon)]).frame(vec![pointer::press(icon)]).frame(vec![pointer::release(icon)]).frame(Vec::new());
    assert!(flyout.get().is_some(), "the icon opens the flyout again while it fades");
    assert_eq!(ctx.layer_id_at(tab), Some(flyout_layer), "the flyout opened again during its fade is above the window over it");
}

/// A titled column with a long label keeps its title centered beside both header buttons.
#[trial]
fn centered_titled_headers_leave_room_for_the_panel_menu_and_close() {
    use craft_ui::menu::PanelRow;

    #[derive(PlainData)]
    struct ThumbnailPanels;

    impl PanelSpecs<u32> for ThumbnailPanels {
        fn spec(&self, panel: &u32) -> PanelSpec {
            PanelSpec::new(if *panel == 10 { "Page thumbnails" } else { "Canvas" })
        }
    }

    impl DockPanels<u32> for ThumbnailPanels {
        fn body(&mut self, _: &u32, _: &mut Ui, _: &mut BodyCx<'_>) {}

        fn panel_rows(&mut self, panel: &u32) -> Vec<PanelRow> {
            if *panel == 10 { vec![PanelRow::Separator] } else { Vec::new() }
        }
    }

    let side = Column::new(vec![Group::new(vec![10], 0)]).with_width(340.0);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, vec![side]));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let specs = Tracked::new(ThumbnailPanels);
    let mut fixture = Fixture::new(move |ui| {
        let config = DockConfig::default().iconic_mode(IconicMode::Rail).titled_headers(true).tab_close_buttons(true).centered_titled_headers(true);
        DockArea::new("Rail dock", Bind::bound(&mut workspace), &specs, &mut ThumbnailPanels, config).show(ui);
    });
    fixture.room(Vec2::new(900.0, 500.0)).settle();

    let named = |role| {
        fixture
            .by_role(role)
            .into_iter()
            .find(|node| fixture.tree().name_of(node.node) == Some("Page thumbnails"))
            .expect("the Page thumbnails pane and title")
    };
    // The panel's title is a tab (L-251).
    let (pane, title) = (named(Role::TAB_PANEL), named(Role::TAB));
    let menu = fixture.by_label("Panel Menu").expect("the host's separate menu");
    let close = fixture.by_label("Close Page thumbnails").expect("the trailing close button");
    assert!((title.rect.center().x - pane.rect.center().x).abs() <= 1.0, "the title is centered across the pane");
    assert!(title.rect.right() < menu.rect.left() && menu.rect.right() < close.rect.left(), "the title and controls do not overlap");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &close).settle();
    assert_eq!(fixture.tree().focused_key(), close.node);
    fixture.access(craft_ui::testing::focus::AccessActionKind::Click, &close).settle();
    assert!(!fixture.by_role(Role::TAB_PANEL).iter().any(|node| fixture.tree().name_of(node.node) == Some("Page thumbnails")));
}

#[trial]
fn a_leading_panel_menu_leaves_header_text_and_actions_available_at_both_widths() {
    use craft_ui::contract::Entry;
    use craft_ui::docking::PanelDocument;
    use craft_ui::menu::{GroupItem, PanelRow};
    use craft_ui::testing::focus::AccessActionKind;

    #[derive(PlainData)]
    struct ThumbnailPanels;

    impl PanelSpecs<u32> for ThumbnailPanels {
        fn spec(&self, panel: &u32) -> PanelSpec {
            if *panel == 10 {
                PanelSpec::new("Page thumbnails").menu_at_start().documents(vec![PanelDocument::new(1, "Review.pdf").shown(true)]).count(12)
            } else {
                PanelSpec::new("Canvas").canvas()
            }
        }
    }

    impl DockPanels<u32> for ThumbnailPanels {
        fn body(&mut self, _: &u32, _: &mut Ui, _: &mut BodyCx<'_>) {}

        fn panel_rows(&mut self, panel: &u32) -> Vec<PanelRow> {
            if *panel == 10 { vec![PanelRow::Item(Entry::new(GroupItem::CollapseToIcons, "Page options"))] } else { Vec::new() }
        }
    }

    let mut normal_count_width = None;
    for width in [380.0, 300.0] {
        let side = Column::new(vec![Group::new(vec![10], 0)]).with_width(width);
        let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, vec![side]));
        let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
        let specs = Tracked::new(ThumbnailPanels);
        let config = DockConfig::default().iconic_mode(IconicMode::Rail).titled_headers(true).tab_close_buttons(true);
        let mut fixture = Fixture::new(move |ui| {
            DockArea::new("Rail dock", Bind::bound(&mut workspace), &specs, &mut ThumbnailPanels, config.clone()).show(ui);
        });
        fixture.room(Vec2::new(900.0, 500.0)).settle();

        let named = |role, name| fixture.by_role(role).into_iter().find(|node| fixture.tree().name_of(node.node) == Some(name)).expect(name);
        let pane = named(Role::TAB_PANEL, "Page thumbnails").rect;
        // The panel's title is a tab (L-251).
        let title = named(Role::TAB, "Page thumbnails").rect;
        let document = named(Role::LABEL, "Review.pdf").rect;
        let count = named(Role::LABEL, "12").rect;
        let menu = fixture.by_label("Panel Menu").expect("the leading menu");
        let close = fixture.by_label("Close Page thumbnails").expect("the trailing Close");
        let title_midpoint = (title.left() + count.right()) / 2.0;
        if width == 380.0 {
            assert!((title_midpoint - pane.center().x).abs() <= 1.0, "normal pane {pane:?}, heading midpoint {title_midpoint}");
            normal_count_width = Some(count.width());
        } else {
            assert!(title_midpoint < pane.center().x - 1.0, "narrow pane {pane:?}, heading midpoint {title_midpoint}");
            assert!((count.width() - normal_count_width.expect("normal width was checked")).abs() <= 1.0, "the narrow header keeps the full count");
        }
        assert!(menu.rect.right() < title.left() && title.right() < document.left());
        assert!(document.right() < count.left() && count.right() < close.rect.left());
        assert!((menu.rect.center().y - close.rect.center().y).abs() <= 1.0);

        fixture.access(AccessActionKind::Focus, &menu).settle();
        assert_eq!(fixture.tree().focused_key(), menu.node);
        fixture.access(AccessActionKind::Click, &menu).settle();
        assert!(fixture.by_label("Page options").is_some());
        fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
        fixture.access(AccessActionKind::Focus, &close).settle();
        assert_eq!(fixture.tree().focused_key(), close.node);
        fixture.access(AccessActionKind::Click, &close).settle();
        assert!(!fixture.by_role(Role::TAB_PANEL).iter().any(|node| fixture.tree().name_of(node.node) == Some("Page thumbnails")));
    }
}

#[derive(PlainData)]
struct RailWithMenu;

impl PanelSpecs<u32> for RailWithMenu {
    fn spec(&self, panel: &u32) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}"))
    }
}

impl DockPanels<u32> for RailWithMenu {
    fn body(&mut self, _: &u32, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn rail_footer(&mut self, _: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        use craft_ui::buttons::IconButton;
        use craft_ui::contract::{PopupKind, Props as _, ShowContainer as _, Trigger};
        use craft_ui::menu::{Menu, MenuItem};
        let opener = IconButton::new(craft_behavior::IconId::new("settings")).label("Rail menu").popup(PopupKind::Menu).show(ui);
        Menu::new("Rail options").opened_by(&opener.response, Trigger::Press).show(ui, |ui, _| {
            MenuItem::new("Rail option").show(ui);
        });
    }
}

/// A popup opened from the fixed rail footer remains interactive at the edge of the window.
#[trial]
fn a_menu_opens_from_the_rail_footer() {
    let side = Column::new(vec![Group::new(vec![10, 11], 0)]).with_iconic(true);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, vec![side]));
    let workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let specs = Tracked::new(RailWithMenu);
    let mut fixture = Fixture::new(move |ui| {
        let config = DockConfig::default().iconic_mode(IconicMode::Rail);
        DockArea::new("Rail dock", Bind::given(Arc::clone(&workspace)), &specs, &mut RailWithMenu, config).rail_footer(10).show(ui);
    });
    fixture.room(Vec2::new(900.0, 500.0)).settle();
    let opener = fixture.by_label("Rail menu").expect("the rail menu button");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Click, &opener).settle();
    assert!(fixture.by_label("Rail option").is_some(), "the footer button opens its menu through accessibility");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert!(fixture.by_label("Rail option").is_none(), "Escape closes the menu");
    fixture.click(&opener).settle();
    assert!(fixture.by_label("Rail option").is_some(), "a pointer press still opens it");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &opener).settle();
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).settle();
    assert!(fixture.by_label("Rail option").is_some(), "Enter opens the focused menu");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    let at = opener.center();
    fixture.frame(vec![pointer::moved(egui::pos2(100.0, 100.0))]);
    fixture.frame(vec![pointer::moved(at), pointer::press(at), pointer::release(at)]).settle();
    assert!(fixture.by_label("Rail option").is_some(), "a same-frame click opens the menu");
}

/// A toolbar of six rail cells beside a side panel.
#[derive(PlainData)]
struct RailTools;

impl PanelSpecs<u32> for RailTools {
    fn spec(&self, panel: &u32) -> PanelSpec {
        if *panel == TOOLS { PanelSpec::new("Tools").grid(DockGrid::rail(6)) } else { PanelSpec::new("Side") }
    }

    fn permissions(&self, panel: &u32) -> Permissions {
        if *panel == TOOLS { Permissions::ALL.collapses(false).shares_column(false) } else { Permissions::ALL }
    }
}

/// Panels that record the rect the toolbar's group gets, the rail's stage.
struct RailStage(Rc<Cell<Option<Rect>>>);

impl DockPanels<u32> for RailStage {
    fn body(&mut self, _: &u32, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn group_view(&mut self, panels: &[u32], _: usize, _: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        if !panels.contains(&TOOLS) {
            return None;
        }
        Some(match at {
            GroupAt::Measure(_) => 0.0,
            GroupAt::Show(rect) => {
                self.0.set(Some(rect));
                rect.height()
            }
        })
    }
}

/// A start dock in `direction` of a toolbar column of two rail steps, at the window edge, and a side column beside it,
/// with `DockConfig::column_cards` set to `cards`: the toolbar's cell, the side column's cell and the rail's stage.
fn rail_dock(cards: ColumnCards, direction: Direction) -> (Rect, Rect, Rect) {
    let columns = vec![Column::new(vec![Group::new(vec![TOOLS], 0)]).with_steps(2), Column::new(vec![Group::new(vec![2], 0)]).with_width(150.0)];
    let root = Node::split(Axis::X, SplitSize::FixedFirst(300.0), Node::dock(DockEdge::Start, columns), Node::tabs(vec![1], 0));
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let placed: Rc<RefCell<Vec<(u32, Rect)>>> = Rc::default();
    let stage: Rc<Cell<Option<Rect>>> = Rc::default();
    let (held, seen, shown, specs) = (Rc::clone(&workspace), Rc::clone(&placed), Rc::clone(&stage), Tracked::new(RailTools));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        let config = DockConfig::default().column_cards(cards);
        let out = DockArea::new("Rail dock", Bind::bound(&mut workspace), &specs, &mut RailStage(Rc::clone(&shown)), config).show(ui);
        *held.borrow_mut() = workspace;
        *seen.borrow_mut() = out.columns;
    });
    fixture.direction(direction).room(Vec2::new(800.0, 500.0)).settle();
    let cell = |panel: u32| placed.borrow().iter().find(|(at, _)| *at == panel).map(|(_, rect)| *rect).expect("the column shows");
    (cell(TOOLS), cell(2), stage.get().expect("the rail's group shows"))
}

/// A docked tool rail shown as a card is inset alike on its outer side, the window edge's, and on its top and bottom,
/// its bar and grip on the card above the rail as without one, and flush with its inner edge; the column beside it starts past its cell; and its
/// rail gets the same width as without the card, so it shows the same steps, its column wider by the inset. Right to
/// left mirrors the outer side.
#[trial]
fn a_rail_card_is_inset_alike_on_three_sides_and_keeps_its_steps() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let rtl = direction == Direction::Rtl;
        let (plain_cell, _, plain) = rail_dock(ColumnCards::None, direction);
        let (cell, side, card) = rail_dock(ColumnCards::All, direction);
        let (outer, inner) =
            if rtl { (cell.right() - card.right(), card.left() - cell.left()) } else { (card.left() - cell.left(), cell.right() - card.right()) };
        let top = (card.top() - cell.top()) - (plain.top() - plain_cell.top());
        let bottom = (cell.bottom() - card.bottom()) - (plain_cell.bottom() - plain.bottom());
        assert!(outer > 0.5, "{direction:?}: the card is inset from the window edge: {card:?} in {cell:?}");
        assert!((top - outer).abs() <= 0.5 && (bottom - outer).abs() <= 0.5, "{direction:?}: insets outer {outer}, top {top}, bottom {bottom}");
        assert!(inner.abs() <= 0.5, "{direction:?}: the card keeps to the inner edge: {card:?} in {cell:?}");
        let clear = if rtl { side.right() <= cell.left() + 0.5 } else { side.left() >= cell.right() - 0.5 };
        assert!(clear, "{direction:?}: the side column {side:?} overlaps the toolbar {cell:?}");
        assert!((card.width() - plain.width()).abs() <= 0.5, "{direction:?}: the rail's stage {card:?} differs from {plain:?} without the card");
        assert!(
            (cell.width() - plain_cell.width() - outer).abs() <= 0.5,
            "{direction:?}: the column {cell:?} grows by the inset from {plain_cell:?}"
        );
    }
}

/// The panel of the card dock's expanded column, and of its column collapsed to icons.
const SIDE: u32 = 2;
const ICONS: u32 = 4;

/// Panels named for the card dock: an expanded column's panel, and a collapsed column's, whose icon the trial finds by
/// its name.
#[derive(PlainData)]
struct CardPanels;

impl PanelSpecs<u32> for CardPanels {
    fn spec(&self, panel: &u32) -> PanelSpec {
        PanelSpec::new(if *panel == ICONS { "Icons" } else { "Side" })
    }
}

/// Panels that record the rect the expanded column's group gets.
struct CardStage(Rc<Cell<Option<Rect>>>);

impl DockPanels<u32> for CardStage {
    fn body(&mut self, panel: &u32, _: &mut Ui, body: &mut BodyCx<'_>) {
        if *panel == SIDE {
            self.0.set(Some(body.rect));
        }
    }
}

/// What a card dock trial reads: the cells of the expanded column and of the column of icons, the body of the expanded
/// column's panel and the icon's cell.
struct CardDock {
    side: Rect,
    icons: Rect,
    body: Rect,
    icon: Rect,
}

/// An end dock in `direction` beside the canvas: an expanded column at the window edge and, inward of it, a column
/// collapsed to icons, with `DockConfig::column_cards` set to `cards`.
fn card_dock(cards: ColumnCards, direction: Direction) -> CardDock {
    let mut iconic = Column::new(vec![Group::new(vec![ICONS], 0)]);
    iconic.iconic = true;
    let columns = vec![Column::new(vec![Group::new(vec![SIDE], 0)]).with_width(220.0), iconic];
    let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, columns));
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let placed: Rc<RefCell<Vec<(u32, Rect)>>> = Rc::default();
    let body: Rc<Cell<Option<Rect>>> = Rc::default();
    let (held, seen, shown, specs) = (Rc::clone(&workspace), Rc::clone(&placed), Rc::clone(&body), Tracked::new(CardPanels));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        let config = DockConfig::default().column_cards(cards);
        let out = DockArea::new("Card dock", Bind::bound(&mut workspace), &specs, &mut CardStage(Rc::clone(&shown)), config).show(ui);
        *held.borrow_mut() = workspace;
        *seen.borrow_mut() = out.columns;
    });
    fixture.direction(direction).room(Vec2::new(900.0, 500.0)).settle();
    let cell = |panel: u32| placed.borrow().iter().find(|(at, _)| *at == panel).map(|(_, rect)| *rect).expect("the column shows");
    let icon = fixture.by_label("Icons").expect("the icon shows").rect;
    CardDock { side: cell(SIDE), icons: cell(ICONS), body: body.get().expect("the side panel shows"), icon }
}

/// The insets of `inner` in `cell` on the outer side, the window edge's (the right in left to right), and on the inner
/// side.
fn sides(cell: Rect, inner: Rect, rtl: bool) -> (f32, f32) {
    if rtl { (inner.left() - cell.left(), cell.right() - inner.right()) } else { (cell.right() - inner.right(), inner.left() - cell.left()) }
}

/// Every docked column shows as a card: the column at the window edge is inset alike on its outer side and its foot,
/// the column of icons inward of it stands a gutter from its card, narrower than the edge's inset, and both cards keep
/// to their inner edges. The columns do not overlap, and each is wider than without cards by its inset, so its
/// content keeps its width. Right to left mirrors the outer sides.
#[trial]
fn every_docked_column_is_a_card_with_gutters_between_them() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let rtl = direction == Direction::Rtl;
        let plain = card_dock(ColumnCards::None, direction);
        let cards = card_dock(ColumnCards::All, direction);
        // Each inset is measured against the same column without cards, so a panel's own padding cancels out.
        let inset = |cell: Rect, inner: Rect, plain_cell: Rect, plain_inner: Rect| {
            let ((outer, inward), (plain_outer, plain_inward)) = (sides(cell, inner, rtl), sides(plain_cell, plain_inner, rtl));
            (outer - plain_outer, inward - plain_inward)
        };
        let (edge, side_inner) = inset(cards.side, cards.body, plain.side, plain.body);
        let foot = (cards.side.bottom() - cards.body.bottom()) - (plain.side.bottom() - plain.body.bottom());
        assert!(edge > 0.5, "{direction:?}: the edge column's card is inset from the window edge: {:?} in {:?}", cards.body, cards.side);
        assert!((foot - edge).abs() <= 0.5, "{direction:?}: the edge column's card is inset {edge} at the edge and {foot} at its foot");
        assert!(side_inner.abs() <= 0.5, "{direction:?}: the edge column's card keeps to its inner edge");
        let (gutter, icons_inner) = inset(cards.icons, cards.icon, plain.icons, plain.icon);
        assert!(
            gutter > 0.5 && gutter < edge,
            "{direction:?}: the icons' card stands a gutter {gutter} from its neighbour's, under the edge's {edge}"
        );
        assert!(icons_inner.abs() <= 0.5, "{direction:?}: the icons' card keeps to its inner edge");
        let apart = if rtl { cards.icons.left() >= cards.side.right() - 0.5 } else { cards.icons.right() <= cards.side.left() + 0.5 };
        assert!(apart, "{direction:?}: the icons' column {:?} overlaps the edge column {:?}", cards.icons, cards.side);
        assert!((cards.body.width() - plain.body.width()).abs() <= 0.5, "{direction:?}: the panel keeps its width in its card");
        assert!((cards.side.width() - plain.side.width() - edge).abs() <= 0.5, "{direction:?}: the edge column grows by its inset");
        assert!((cards.icons.width() - plain.icons.width() - gutter).abs() <= 0.5, "{direction:?}: the icons' column grows by its gutter");
    }
}

/// The top of the expanded column's panel body in the card dock, with the column bar `size.bar.column` set to `bar`
/// points when given.
fn body_top(bar: Option<f32>) -> f32 {
    let mut iconic = Column::new(vec![Group::new(vec![ICONS], 0)]);
    iconic.iconic = true;
    let columns = vec![Column::new(vec![Group::new(vec![SIDE], 0)]).with_width(220.0), iconic];
    let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, columns));
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let body: Rc<Cell<Option<Rect>>> = Rc::default();
    let (held, shown, specs) = (Rc::clone(&workspace), Rc::clone(&body), Tracked::new(CardPanels));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        let _ = DockArea::new("Bar dock", Bind::bound(&mut workspace), &specs, &mut CardStage(Rc::clone(&shown)), DockConfig::default()).show(ui);
        *held.borrow_mut() = workspace;
    });
    let mut root = RootEnv::default();
    if let Some(bar) = bar {
        let mut sizes = AppSizes::default();
        sizes.all.insert("size.bar.column".to_owned(), SizeValue::Number(bar));
        root.sizes = Arc::new(sizes);
    }
    fixture.root(root).room(Vec2::new(900.0, 500.0)).settle();
    body.get().expect("the side panel shows").top()
}

/// A dock column's bar is `size.bar.column` high: an app that sets it lower (VectorCraft's 14 points) raises the
/// column's groups by the difference from the built-in small control height.
#[trial]
fn a_columns_bar_is_as_high_as_its_token() {
    let built_in = body_top(None);
    let low = body_top(Some(14.0));
    assert!(low < built_in - 0.5, "a lower column bar raises the column's groups: {low} against {built_in}");
}

/// `ColumnCards::Stepped` (VectorCraft's dock) shows the tool rail as the card `ColumnCards::All` shows, and the panel
/// column beside it flush, as wide as with no cards; neither overlaps the other. Right to left mirrors it.
#[trial]
fn only_the_tool_rail_is_a_card_with_stepped_cards() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let (_, plain_side, _) = rail_dock(ColumnCards::None, direction);
        let (all_cell, _, all_stage) = rail_dock(ColumnCards::All, direction);
        let (cell, side, stage) = rail_dock(ColumnCards::Stepped, direction);
        assert!(
            (stage.min - all_stage.min).length() <= 0.5 && (stage.size() - all_stage.size()).length() <= 0.5,
            "{direction:?}: the rail's card {stage:?} is the one all cards give, {all_stage:?}"
        );
        assert!((cell.width() - all_cell.width()).abs() <= 0.5, "{direction:?}: the toolbar {cell:?} is as wide as with all cards, {all_cell:?}");
        assert!(
            (side.width() - plain_side.width()).abs() <= 0.5,
            "{direction:?}: the panel column {side:?} is no card: as wide as {plain_side:?} without cards"
        );
        let clear = if direction == Direction::Rtl { side.right() <= cell.left() + 0.5 } else { side.left() >= cell.right() - 0.5 };
        assert!(clear, "{direction:?}: the panel column {side:?} overlaps the toolbar {cell:?}");
    }
}

/// Panels that record the rect of the canvas's group (panel 1), which they draw themselves.
struct CanvasStage(Rc<Cell<Option<Rect>>>);

impl DockPanels<u32> for CanvasStage {
    fn body(&mut self, _: &u32, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn group_view(&mut self, panels: &[u32], _: usize, _: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        if !panels.contains(&1) {
            return None;
        }
        Some(match at {
            GroupAt::Measure(_) => 0.0,
            GroupAt::Show(rect) => {
                self.0.set(Some(rect));
                rect.height()
            }
        })
    }
}

/// The room between the canvas and the end dock of the card dock's columns, with `DockConfig::flush_docks` set to
/// `flush`.
fn canvas_to_dock(flush: bool, direction: Direction) -> f32 {
    let mut iconic = Column::new(vec![Group::new(vec![ICONS], 0)]);
    iconic.iconic = true;
    let columns = vec![Column::new(vec![Group::new(vec![SIDE], 0)]).with_width(220.0), iconic];
    let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, columns));
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let placed: Rc<RefCell<Vec<(u32, Rect)>>> = Rc::default();
    let canvas: Rc<Cell<Option<Rect>>> = Rc::default();
    let (held, seen, shown, specs) = (Rc::clone(&workspace), Rc::clone(&placed), Rc::clone(&canvas), Tracked::new(CardPanels));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        let config = DockConfig::default().flush_docks(flush);
        let out = DockArea::new("Flush dock", Bind::bound(&mut workspace), &specs, &mut CanvasStage(Rc::clone(&shown)), config).show(ui);
        *held.borrow_mut() = workspace;
        *seen.borrow_mut() = out.columns;
    });
    fixture.direction(direction).room(Vec2::new(900.0, 500.0)).settle();
    let icons = placed.borrow().iter().find(|(at, _)| *at == ICONS).map(|(_, rect)| *rect).expect("the icons' column shows");
    let canvas = canvas.get().expect("the canvas shows");
    if direction == Direction::Rtl { canvas.left() - icons.right() } else { icons.left() - canvas.right() }
}

/// A flush dock (`DockConfig::flush_docks`, VectorCraft's) meets the canvas with no gap and without overlapping it; by
/// default a gap parts them. Right to left mirrors it.
#[trial]
fn a_flush_dock_meets_the_canvas() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let (gap, flush) = (canvas_to_dock(false, direction), canvas_to_dock(true, direction));
        assert!(gap > 0.5, "{direction:?}: a gap {gap} parts the canvas from the dock by default");
        assert!(flush.abs() <= 0.5, "{direction:?}: the flush dock stands {flush} from the canvas");
    }
}

/// The panel whose body holds a row of buttons wider than the room the layout gives it.
const WIDE: u32 = 7;
/// The buttons' label.
const WIDE_LABEL: &str = "A button with a long label";

/// The wide panel's group follows its content's least width (`PanelSpec::least_width_from_content`).
#[derive(PlainData)]
struct FromContent;

/// The wide panel's group takes only its limits.
#[derive(PlainData)]
struct LimitsOnly;

/// The wide panel's spec, with `from_content` asking for its content's least width.
fn wide_spec(panel: &u32, from_content: bool) -> PanelSpec {
    let spec = PanelSpec::new(format!("Panel {panel}"));
    if *panel == WIDE && from_content { spec.least_width_from_content() } else { spec }
}

impl PanelSpecs<u32> for FromContent {
    fn spec(&self, panel: &u32) -> PanelSpec {
        wide_spec(panel, true)
    }
}

impl PanelSpecs<u32> for LimitsOnly {
    fn spec(&self, panel: &u32) -> PanelSpec {
        wide_spec(panel, false)
    }
}

/// The wide panel's group follows its content's least width under limits whose largest width is narrower than the
/// layout's pane.
#[derive(PlainData)]
struct CappedFromContent;

impl PanelSpecs<u32> for CappedFromContent {
    fn spec(&self, panel: &u32) -> PanelSpec {
        let spec = wide_spec(panel, true);
        if *panel == WIDE { spec.limits(SizeLimits { min: Vec2::ZERO, max: Some(Vec2::new(20.0, SizeLimits::BOUND)) }) } else { spec }
    }
}

/// The wide panel asks for its content's least width, and its body is the app's own egui code
/// (`PanelSpec::host_body`), which the area does not measure.
#[derive(PlainData)]
struct HostedFromContent;

impl PanelSpecs<u32> for HostedFromContent {
    fn spec(&self, panel: &u32) -> PanelSpec {
        let spec = wide_spec(panel, true);
        if *panel == WIDE { spec.host_body() } else { spec }
    }
}

/// The wide panel's row of buttons, as many as the cell holds. With `kept`, the shown body keeps the count in memory
/// under its own id and every run reads it from there, as a body that shows state it keeps by id does.
struct WideBody {
    buttons: Rc<Cell<usize>>,
    kept: bool,
}

impl DockPanels<u32> for WideBody {
    fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if *panel == WIDE {
            let count = if self.kept {
                let key = ui.scope_id().with("buttons");
                if ui.is_visible() {
                    ui.ctx().data_mut(|data| data.insert_temp(key, self.buttons.get()));
                }
                ui.ctx().data(|data| data.get_temp::<usize>(key)).unwrap_or(1)
            } else {
                self.buttons.get()
            };
            Row::new().show(ui, |ui, _| {
                for _ in 0..count {
                    Button::new(WIDE_LABEL).show(ui);
                }
            });
        }
    }
}

/// A dock area over `layout` with `specs`, its wide panel showing as many buttons as `body` holds.
fn wide_area<S: PanelSpecs<u32> + PlainData + 'static>(layout: Layout<u32>, specs: S, mut body: WideBody) -> Fixture {
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
    let (held, specs) = (Rc::clone(&workspace), Tracked::new(specs));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        DockArea::new("Wide dock", Bind::bound(&mut workspace), &specs, &mut body, DockConfig::default()).show(ui);
        *held.borrow_mut() = workspace;
    });
    fixture.room(Vec2::new(900.0, 500.0)).settle();
    fixture
}

/// The rects of the wide panel's group and of its buttons.
fn wide_shown(fixture: &Fixture) -> (Rect, Vec<Rect>) {
    let tree = fixture.tree();
    let buttons: Vec<Rect> = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .filter(|button| craft_ui::testing::access::name(tree, button.node) == Some(WIDE_LABEL))
        .map(|button| button.rect)
        .collect();
    let first = *buttons.first().expect("the wide panel shows its buttons");
    let group = fixture
        .by_role(Role::TAB_PANEL)
        .into_iter()
        .map(|group| group.rect)
        .find(|rect| rect.x_range().contains(first.left() + 0.5) && rect.y_range().contains(first.center().y))
        .expect("the wide panel's group shows");
    (group, buttons)
}

/// The rects of the wide panel's group and of its one button, in a dock area over `layout` with `specs`.
fn wide_group<S: PanelSpecs<u32> + PlainData + 'static>(layout: Layout<u32>, specs: S) -> (Rect, Rect) {
    let (group, buttons) = wide_shown(&wide_area(layout, specs, WideBody { buttons: Rc::new(Cell::new(1)), kept: false }));
    (group, buttons[0])
}

/// A split that gives the wide panel a first pane narrower than its button.
fn narrow_split() -> Layout<u32> {
    Layout::new(Some(Node::split(Axis::X, SplitSize::FixedFirst(40.0), Node::tabs(vec![WIDE], 0), Node::tabs(vec![1], 0))), Vec::new())
}

/// A dock column, at the end of the window, narrower than the wide panel's button.
fn narrow_column() -> Layout<u32> {
    let columns = vec![Column::new(vec![Group::new(vec![WIDE], 0)]).with_width(40.0)];
    Layout::new(Some(Node::split(Axis::X, SplitSize::Ratio(0.7), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, columns))), Vec::new())
}

/// A floating window narrower than the wide panel's button.
fn narrow_window() -> Layout<u32> {
    let at = Rect::from_min_size(Pos2::new(100.0, 80.0), Vec2::new(40.0, 200.0));
    Layout::new(None, vec![Floating::new(100, Column::new(vec![Group::new(vec![WIDE], 0)]), at)])
}

/// A panel whose least width follows its content keeps its group wide enough for its button at the button's least, in
/// a split pane, a dock column and a floating window that the layout makes narrower; a panel that asks only for its
/// limits narrows past the button, which then sticks out of its group.
#[trial]
fn a_panels_least_width_from_its_content_keeps_its_group_as_wide_as_its_content() {
    for (place, layout) in [("split", narrow_split as fn() -> Layout<u32>), ("column", narrow_column), ("window", narrow_window)] {
        let (narrow, cut) = wide_group(layout(), LimitsOnly);
        assert!(!narrow.contains_rect(cut), "{place}: without it the button {cut:?} sticks out of the group {narrow:?}");
        let (group, button) = wide_group(layout(), FromContent);
        assert!(group.contains_rect(button), "{place}: the button {button:?} stands inside the group {group:?}");
        assert!(group.width() > narrow.width(), "{place}: the group {group:?} is wider than the layout gave it {narrow:?}");
    }
}

/// The least width follows the content as it changes: a row that gains buttons widens its group in the next passes,
/// and every button stays inside it, also where the body keeps what it shows in memory by its id; a row that loses
/// them narrows it again.
#[trial]
fn a_panels_least_width_from_its_content_follows_the_content_as_it_changes() {
    for kept in [false, true] {
        let buttons = Rc::new(Cell::new(1));
        let mut fixture = wide_area(narrow_split(), FromContent, WideBody { buttons: Rc::clone(&buttons), kept });
        let (before, _) = wide_shown(&fixture);
        buttons.set(3);
        fixture.frame(Vec::new()).settle();
        let (after, shown) = wide_shown(&fixture);
        assert_eq!(shown.len(), 3, "kept {kept}: the row shows its three buttons");
        assert!(after.width() > before.width(), "kept {kept}: the group {after:?} widened from {before:?}");
        assert!(shown.iter().all(|button| after.contains_rect(*button)), "kept {kept}: every button {shown:?} stands inside {after:?}");
        buttons.set(1);
        fixture.frame(Vec::new()).settle();
        let (fewer, _) = wide_shown(&fixture);
        assert!(fewer.width() < after.width(), "kept {kept}: the group {fewer:?} narrowed from {after:?}");
    }
}

/// The spec changes while the panel content and workspace stay the same. Both the body and
/// the content-derived minimum must follow the new inset, even when the dock can replay its tree.
#[trial]
fn changing_a_panels_body_padding_remeasures_its_unchanged_content() {
    #[derive(PlainData)]
    struct Flush(bool);

    impl PanelSpecs<u32> for Flush {
        fn spec(&self, panel: &u32) -> PanelSpec {
            let spec = wide_spec(panel, true);
            if self.0 && *panel == WIDE { spec.body_pad(Pad::None) } else { spec }
        }
    }

    struct Buttons;

    impl DockPanels<u32> for Buttons {
        fn content(&self, _: &u32) -> Option<u64> {
            Some(0)
        }

        fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
            if *panel == WIDE {
                Button::new(WIDE_LABEL).show(ui);
            }
        }
    }

    let specs = Rc::new(RefCell::new(Tracked::new(Flush(false))));
    let held = Rc::clone(&specs);
    let mut workspace = Arc::new(Workspace::new(narrow_split()));
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Wide dock", Bind::bound(&mut workspace), &*held.borrow(), &mut Buttons, DockConfig::default()).show(ui);
    });
    fixture.room(Vec2::new(900.0, 500.0)).settle().idle(1);
    let (padded, before) = wide_shown(&fixture);
    specs.borrow_mut().edit(|spec| spec.0 = true);
    fixture.frame(Vec::new()).settle();
    let (flush, after) = wide_shown(&fixture);
    assert!(flush.width() < padded.width(), "removing the inset narrows the group's minimum");
    assert!(after[0].left() - flush.left() < before[0].left() - padded.left(), "the button moves toward the edge");
    assert!(flush.contains_rect(after[0]), "the measured body still fits its button");
    specs.borrow_mut().edit(|spec| spec.0 = false);
    fixture.frame(Vec::new()).settle();
    let (restored, _) = wide_shown(&fixture);
    assert!(restored.width() > flush.width(), "restoring the inset raises the minimum again");
}

/// The least width from the content wins over a largest width in the panel's limits that is narrower: the group still
/// holds its button.
#[trial]
fn a_panels_least_width_from_its_content_wins_over_a_narrower_largest_width() {
    for (place, layout) in [("split", narrow_split as fn() -> Layout<u32>), ("column", narrow_column), ("window", narrow_window)] {
        let (group, button) = wide_group(layout(), CappedFromContent);
        assert!(group.contains_rect(button), "{place}: the button {button:?} stands inside the group {group:?}");
    }
}

/// A panel whose body is the app's own egui code is not measured: asking for its content's least width leaves its group
/// at the width the layout gives it, as a panel that asks only for its limits.
#[trial]
fn a_host_body_panel_keeps_the_width_the_layout_gives_it() {
    let (limits, _) = wide_group(narrow_split(), LimitsOnly);
    let (hosted, button) = wide_group(narrow_split(), HostedFromContent);
    assert!(!hosted.contains_rect(button), "the button {button:?} sticks out of the group {hosted:?}");
    assert!((hosted.width() - limits.width()).abs() <= 0.5, "the group {hosted:?} keeps the layout's width {limits:?}");
}

/// The wide panel is a later tab or a later group in the same floating window.
fn non_anchor_window(stacked: bool) -> Layout<u32> {
    let mut layout = narrow_window();
    layout.floating[0].column.groups =
        if stacked { vec![Group::new(vec![1], 0), Group::new(vec![WIDE], 0)] } else { vec![Group::new(vec![1, WIDE], 1)] };
    layout
}

/// Every tab and group shares its floating window's width floor, even when the content-sized panel is not the
/// anchor. The floor follows changes in its content and wins over a narrower maximum on the anchor.
#[trial]
fn a_non_anchor_panels_content_sizes_its_floating_window() {
    for stacked in [false, true] {
        let layout = || non_anchor_window(stacked);
        let (narrow, cut) = wide_group(layout(), LimitsOnly);
        assert!(!narrow.contains_rect(cut), "without the option the button {cut:?} sticks out of {narrow:?}");
        let (hosted, _) = wide_group(layout(), HostedFromContent);
        assert!((hosted.width() - narrow.width()).abs() <= 0.5, "a hosted panel keeps the saved width");
        let buttons = Rc::new(Cell::new(1));
        let mut fixture = wide_area(layout(), FromContent, WideBody { buttons: Rc::clone(&buttons), kept: false });
        let (before, shown) = wide_shown(&fixture);
        assert!(before.contains_rect(shown[0]), "the non-anchor button {:?} fits {before:?}", shown[0]);
        buttons.set(3);
        fixture.frame(Vec::new()).settle();
        let (after, shown) = wide_shown(&fixture);
        assert!(after.width() > before.width(), "the window widens with its non-anchor panel");
        assert!(shown.iter().all(|button| after.contains_rect(*button)), "all buttons {shown:?} fit {after:?}");
        buttons.set(1);
        fixture.frame(Vec::new()).settle();
        assert!(wide_shown(&fixture).0.width() < after.width(), "the window narrows with its content");
        let (capped, button) = wide_group(layout(), CappedAnchor);
        assert!(capped.contains_rect(button), "the anchor's maximum gives way to the content floor");
    }
}

#[derive(PlainData)]
struct CappedAnchor;

impl PanelSpecs<u32> for CappedAnchor {
    fn spec(&self, panel: &u32) -> PanelSpec {
        let spec = wide_spec(panel, true);
        if *panel == 1 { spec.limits(SizeLimits::new(Vec2::ZERO, Vec2::new(40.0, SizeLimits::BOUND))) } else { spec }
    }
}

#[derive(PlainData)]
struct SteppedFromContent;

impl PanelSpecs<u32> for SteppedFromContent {
    fn spec(&self, panel: &u32) -> PanelSpec {
        let spec = wide_spec(panel, true);
        if *panel == WIDE { spec.grid(grid()) } else { spec }
    }
}

/// A floating column with steps keeps their width even when a later panel measures wider content.
#[trial]
fn a_non_anchor_panels_content_does_not_widen_a_stepped_window() {
    let mut layout = non_anchor_window(false);
    layout.floating[0].column.steps = Some(1);
    let buttons = Rc::new(Cell::new(1));
    let mut fixture = wide_area(layout, SteppedFromContent, WideBody { buttons: Rc::clone(&buttons), kept: false });
    let (before, shown) = wide_shown(&fixture);
    assert!(!before.contains_rect(shown[0]), "the steps stay narrower than the content");
    buttons.set(3);
    fixture.frame(Vec::new()).settle();
    let (after, _) = wide_shown(&fixture);
    assert!((after.width() - before.width()).abs() <= 0.5, "the steps keep their width as content grows");
}

/// Groups and controls keep their identity across scrolling transitions and tab reordering.
#[trial]
fn expanded_column_ids_survive_the_scrolling_boundary() {
    for iconic in [false, true] {
        let columns = vec![Column::new(vec![Group::new(vec![10, 13], 0), Group::new(vec![11], 0)]), Column::new(vec![Group::new(vec![12], 0)])];
        let columns = columns.into_iter().map(|column| column.with_iconic(iconic)).collect();
        let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, columns));
        let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
        let held = Rc::clone(&workspace);
        let specs = Tracked::new(TallBodies);
        let mut fixture = Fixture::new(move |ui| {
            DockArea::new("Stable dock", Bind::given(Arc::clone(&held.borrow())), &specs, &mut TallBodies, DockConfig::default()).show(ui);
        });
        craft_ui::testing::audit_replays(fixture.ctx(), true);
        fixture.room(Vec2::new(900.0, 700.0)).settle();
        let identities = |fixture: &Fixture| {
            let role = if iconic { Role::BUTTON } else { Role::TAB };
            // Iconic buttons are positional CELL parts; keep the first slot's ID as its panel changes.
            let first = if iconic { end_columns(workspace.borrow().layout())[0].groups[0].panels[0] } else { 10 };
            let mut ids: Vec<_> = [format!("Panel {first}"), "Panel 12".to_owned()]
                .iter()
                .map(|label| {
                    fixture
                        .by_role(role)
                        .into_iter()
                        .find(|node| craft_ui::testing::access::name(fixture.tree(), node.node) == Some(label.as_str()))
                        .expect("the panel control shows")
                        .node
                })
                .collect();
            if !iconic {
                ids.extend(["Body 10", "Body 12"].iter().map(|label| fixture.by_label(label).expect("the body shows").node));
            }
            ids
        };
        let before = identities(&fixture);
        let short = if iconic { 60.0 } else { 200.0 };
        for height in [700.0, short, 700.0, short] {
            fixture.room(Vec2::new(900.0, height)).settle();
            assert_eq!(identities(&fixture), before, "group and control IDs survive height {height}");
            let mut layout = workspace.borrow().layout().clone();
            let Some(Node::Split { second, .. }) = layout.root.as_mut() else { panic!("the split remains") };
            let Node::Dock { columns, .. } = &mut **second else { panic!("the dock remains") };
            let group = &mut columns[0].groups[0];
            group.panels.swap(0, 1);
            group.active = 1 - group.active;
            *workspace.borrow_mut() = Arc::new(Workspace::new(layout));
            fixture.settle();
            assert_eq!(identities(&fixture), before, "group and control IDs survive reordering at height {height}");
        }
    }
}

/// The first panel of [`FloorSpecs`] with a most height.
const CAPPED: u32 = 20;

#[derive(PlainData)]
struct FloorSpecs;

impl PanelSpecs<u32> for FloorSpecs {
    fn spec(&self, panel: &u32) -> PanelSpec {
        let (least, most) = (Vec2::new(0.0, 80.0), Vec2::new(SizeLimits::BOUND, 120.0));
        let limits = if *panel >= CAPPED { SizeLimits::new(least, most) } else { SizeLimits::at_least(least) };
        let spec = PanelSpec::new(format!("Panel {panel}")).limits(limits);
        if *panel == 11 { spec.heights(DockHeights::new(380.0).compact(380.0)) } else { spec }
    }
}

/// The first panel, the rect and the clip of each group's view in the last pass.
type ShownViews = Rc<RefCell<Vec<(u32, Rect, Rect)>>>;

struct FloorViews {
    shown: ShownViews,
    apart: bool,
}

impl DockPanels<u32> for FloorViews {
    fn body(&mut self, _: &u32, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn group_view(&mut self, panels: &[u32], _: usize, ui: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        let panel = *panels.first()?;
        if panel < 10 {
            return None;
        }
        Some(match at {
            GroupAt::Measure(_) => 100.0,
            GroupAt::Show(rect) => {
                self.shown.borrow_mut().push((panel, rect, ui.clip_rect()));
                rect.height()
            }
        })
    }

    fn group_view_apart(&self, panels: &[u32], _: usize) -> bool {
        self.apart && panels.iter().all(|panel| *panel >= 10)
    }
}

/// A workspace with a dock column of three open groups with the saved heights `saved`.
fn floor_workspace(saved: [Option<f32>; 3]) -> Arc<Workspace<u32>> {
    column_workspace((10..13).zip(saved))
}

/// A workspace with a dock column of open groups, each of one panel and with the height saved for it.
fn column_workspace(groups: impl IntoIterator<Item = (u32, Option<f32>)>) -> Arc<Workspace<u32>> {
    let group = |(panel, saved)| {
        let mut group = Group::new(vec![panel], 0);
        group.height = saved;
        group
    };
    let dock = Node::dock(DockEdge::End, vec![Column::new(groups.into_iter().map(group).collect())]);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), dock);
    Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))
}

/// The area of [`floor_workspace`], whose resizes the host applies each pass, and the views it showed last.
fn floor_area(saved: [Option<f32>; 3]) -> (Fixture, ShownViews) {
    let (fixture, shown, _) = hosted_floor_area(saved);
    (fixture, shown)
}

/// The workspace a host draws: while it is `None`, the host draws no area.
type HostedWorkspace = Rc<RefCell<Option<Arc<Workspace<u32>>>>>;

/// [`floor_area`], with the workspace the host draws.
fn hosted_floor_area(saved: [Option<f32>; 3]) -> (Fixture, ShownViews, HostedWorkspace) {
    hosted_column_area(floor_workspace(saved))
}

/// The area of `workspace`, whose resizes the host applies each pass, the views it showed last and the workspace the host
/// draws.
fn hosted_column_area(workspace: Arc<Workspace<u32>>) -> (Fixture, ShownViews, HostedWorkspace) {
    let hosted = Rc::new(RefCell::new(Some(workspace)));
    let host = Rc::clone(&hosted);
    let shown = ShownViews::default();
    let mut panels = FloorViews { shown: Rc::clone(&shown), apart: false };
    let specs = Tracked::new(FloorSpecs);
    let fixture = Fixture::new(move |ui| {
        panels.shown.borrow_mut().clear();
        let mut hosted = host.borrow_mut();
        let Some(workspace) = hosted.as_mut() else { return };
        let out = DockArea::new("Filling group", Bind::given(Arc::clone(workspace)), &specs, &mut panels, DockConfig::default()).show(ui);
        for action in out.actions {
            drop(Arc::make_mut(workspace).apply(action, false, |_| Permissions::ALL));
        }
    });
    (fixture, shown, hosted)
}

/// The height saved for a column's last open group, left from an earlier drag or a taller window, does not make the
/// column scroll over blank room: the group fills what the others leave. The column scrolls once the groups' least
/// heights do not fit, and then the last group is shorter than the height saved for it.
#[trial]
fn a_column_does_not_scroll_for_the_height_saved_for_its_last_group() {
    let saved = 400.0;
    let (mut fixture, shown) = floor_area([None, None, Some(saved)]);
    for (height, fits) in [(1000.0, true), (500.0, true), (200.0, false), (500.0, true)] {
        fixture.room(Vec2::new(900.0, height)).settle();
        let views = shown.borrow();
        assert_eq!(views.iter().all(|(_, rect, clip)| clip.contains_rect(*rect)), fits, "room {height}: {views:?}");
        let (_, last, _) = views.iter().find(|(panel, _, _)| *panel == 12).expect("the last group's view runs");
        assert!(height > 500.0 || last.height() < saved, "room {height}: the last group takes the room left: {last:?}");
    }
}

/// While the divider above the last group of a scrolled column is dragged up, the column keeps its height, so the
/// divider stays under the pointer: the scroll does not shift it, however long the pointer rests. The release lets the
/// column take its new, shorter height.
#[trial]
fn a_scrolled_columns_divider_stays_under_the_pointer() {
    // The first group was never resized: it takes none of the room the drag frees.
    let (mut fixture, shown, hosted) = hosted_floor_area([None, Some(500.0), None]);
    fixture.room(Vec2::new(900.0, 400.0)).settle();
    let view = |panel: u32| shown.borrow().iter().find(|(shown, _, _)| *shown == panel).expect("the group's view runs").1;
    fixture.frame(vec![pointer::moved(Pos2::new(view(10).center().x, 200.0))]);
    for _ in 0..12 {
        fixture.frame(vec![pointer::wheel(-200.0)]);
    }
    fixture.settle();
    let (above, last) = (view(11), view(12));
    assert!(last.bottom() <= 400.0, "the column is scrolled to its end: {last:?}");
    let grip = Pos2::new(above.center().x, above.bottom());
    let up = Vec2::new(0.0, -60.0);
    fixture.drag_hold_at(grip, up);
    for _ in 0..8 {
        fixture.frame(Vec::new());
    }
    let held = view(11);
    assert!((held.bottom() - (grip.y + up.y)).abs() < 1.0, "the divider is at the pointer: {held:?} for {}", grip.y + up.y);
    assert!((above.height() - held.height() + up.y).abs() < 1.0, "the group above it shrinks by the drag: {above:?} to {held:?}");
    fixture.release_at(grip + up).settle();
    let (released, last) = (view(11), view(12));
    assert!((released.height() - held.height()).abs() < 1.0, "the release keeps the dragged height: {released:?} for {held:?}");
    assert!((last.bottom() - 400.0).abs() < 1.0, "no room is left under the last group: {last:?}");
    assert_eq!(saved_height(&hosted, 2), None, "the room the last group took during the drag is not saved for it");

    // The column still scrolls, so the divider goes back down and the column gets longer.
    let grip = Pos2::new(released.center().x, released.bottom());
    let down = Vec2::new(0.0, 40.0);
    fixture.drag_hold_at(grip, down);
    for _ in 0..8 {
        fixture.frame(Vec::new());
    }
    let grown = view(11);
    assert!((grown.height() - released.height() - down.y).abs() < 1.0, "the group grows by the drag: {released:?} to {grown:?}");
    fixture.release_at(grip + down).settle();
    assert!((view(11).height() - grown.height()).abs() < 1.0, "the release keeps it: {:?}", view(11));

    // The middle button drags a divider too.
    for _ in 0..12 {
        fixture.frame(vec![pointer::wheel(-200.0)]);
    }
    fixture.settle();
    let above = view(11);
    let grip = Pos2::new(above.center().x, above.bottom());
    let middle = |pos, pressed| egui::Event::PointerButton { pos, button: PointerButton::Middle, pressed, modifiers: Modifiers::NONE };
    fixture.frame(vec![pointer::moved(grip)]).frame(vec![middle(grip, true)]);
    fixture.frame(vec![pointer::moved(grip + up / 2.0)]).frame(vec![pointer::moved(grip + up)]);
    for _ in 0..8 {
        fixture.frame(Vec::new());
    }
    let held = view(11);
    assert!((above.height() - held.height() + up.y).abs() < 1.0, "the middle button's drag: {above:?} to {held:?}");
    fixture.frame(vec![middle(grip + up, false)]).settle();
}

/// A drag that makes a scrolling column's groups fit leaves them as it shows them: at the release the column stops
/// scrolling, and a group above the divider that was never resized does not take a share of the free room.
#[trial]
fn a_drag_that_ends_a_columns_scroll_keeps_the_groups_heights() {
    // The passes between the last move and the release: none in a quick drag.
    for rests in [0, 8] {
        let (mut fixture, shown) = floor_area([None, Some(500.0), None]);
        fixture.room(Vec2::new(900.0, 700.0)).settle();
        let view = |panel: u32| shown.borrow().iter().find(|(shown, _, _)| *shown == panel).expect("the group's view runs").1;
        let fits = || shown.borrow().iter().all(|(_, rect, clip)| clip.contains_rect(*rect));
        assert!(!fits(), "the column scrolls: {:?}", shown.borrow());
        let (unsized_group, above) = (view(10), view(11));
        let grip = Pos2::new(above.center().x, above.bottom());
        let up = Vec2::new(0.0, -250.0);
        fixture.drag_hold_at(grip, up / 50.0).frame(vec![pointer::moved(grip + up)]);
        for _ in 0..rests {
            fixture.frame(Vec::new());
        }
        fixture.release_at(grip + up).settle();
        assert!(fits(), "the column no longer scrolls: {:?}", shown.borrow());
        let released = [view(10), view(11)];
        assert!((released[0].height() - unsized_group.height()).abs() < 1.0, "rests {rests}: {unsized_group:?} to {released:?}");
        assert!((released[1].height() - above.height() - up.y).abs() < 1.0, "rests {rests}: {above:?} to {released:?}");
    }
}

/// A drag that makes a scrolling column's groups fit and goes back before the release resizes only the groups at the
/// divider: in a taller window the group that was never resized takes its share of the room as before the drag.
#[trial]
fn a_drag_up_and_back_leaves_an_unsized_group_unsized() {
    let (mut fixture, shown) = floor_area([None, Some(500.0), None]);
    let unsized_group = || shown.borrow().iter().find(|(panel, _, _)| *panel == 10).expect("the group's view runs").1.height();
    let (tall, short) = (Vec2::new(900.0, 1000.0), Vec2::new(900.0, 700.0));
    fixture.room(tall).settle();
    let share = unsized_group();
    fixture.room(short).settle();
    assert!(unsized_group() < share - 1.0, "the group is at its minimum while the column scrolls");
    let above = shown.borrow().iter().find(|(panel, _, _)| *panel == 11).expect("the group's view runs").1;
    let grip = Pos2::new(above.center().x, above.bottom());
    fixture.drag_hold_at(grip, Vec2::new(0.0, -250.0));
    fixture.frame(vec![pointer::moved(grip)]).frame(Vec::new());
    fixture.release_at(grip).settle();
    fixture.room(tall).settle();
    assert!((unsized_group() - share).abs() < 1.0, "the group still shares the room: {} for {share}", unsized_group());
}

/// A window that grows and shrinks back during a drag does not end it: the divider stays under the pointer, the column
/// and its scroll are as before, and a group that was never resized gets no saved height until the release.
#[trial]
fn a_window_resized_during_a_drag_does_not_end_it() {
    // The drag starts with the column at its top, or scrolled to its end.
    for (height, scrolled, up) in [(700.0, false, 100.0), (500.0, true, 60.0)] {
        let (mut fixture, shown, hosted) = hosted_floor_area([None, Some(500.0), None]);
        let view = |panel: u32| shown.borrow().iter().find(|(shown, _, _)| *shown == panel).expect("the group's view runs").1;
        let fits = || shown.borrow().iter().all(|(_, rect, clip)| clip.contains_rect(*rect));
        let saved = || {
            let hosted = hosted.borrow();
            end_columns(hosted.as_ref().expect("the host draws a workspace").layout())[0].groups[0].height
        };
        let (tall, short) = (Vec2::new(900.0, 1000.0), Vec2::new(900.0, height));
        fixture.room(short).settle();
        assert!(!fits(), "the column scrolls: {:?}", shown.borrow());
        if scrolled {
            fixture.frame(vec![pointer::moved(Pos2::new(view(10).center().x, 200.0))]);
            for _ in 0..12 {
                fixture.frame(vec![pointer::wheel(-200.0)]);
            }
            fixture.settle();
        }
        let grip = Pos2::new(view(11).center().x, view(11).bottom());
        let to = grip - Vec2::new(0.0, up);
        fixture.drag_hold_at(grip, to - grip);
        let held = [view(10), view(11), view(12)];
        for room in [tall, short] {
            fixture.room(room).frame(Vec::new()).frame(Vec::new());
            assert_eq!(saved(), None, "room {room}: the drag has not ended");
            assert!((view(10).height() - held[0].height()).abs() < 1.0, "room {room}: {:?} for {:?}", view(10), held[0]);
            assert!((view(11).bottom() - to.y).abs() < 1.0, "room {room}: the divider is at the pointer: {:?} for {}", view(11), to.y);
        }
        for (panel, held) in (10..).zip(held) {
            assert!((view(panel).height() - held.height()).abs() < 1.0, "the column is as before: {:?} for {held:?}", view(panel));
        }

        // In the taller window the groups fit, so the divider stops at the last group's minimum. The release saves the
        // heights the drag shows.
        fixture.room(tall).frame(vec![pointer::moved(Pos2::new(to.x, 995.0))]).frame(Vec::new());
        assert!(fits(), "the last group stays in view: {:?}", shown.borrow());
        fixture.frame(vec![pointer::moved(to)]).frame(Vec::new());
        fixture.release_at(to).settle();
        assert!(saved().is_some_and(|height| (height - held[0].height()).abs() < 1.0), "the release saves it: {:?}", saved());
        assert!((view(11).bottom() - to.y).abs() < 1.0, "the release leaves the divider there: {:?} for {}", view(11), to.y);
    }
}

/// A drag that ends while the host draws no area leaves nothing for the workspace drawn there next: its groups keep the
/// heights saved for them, and a group without one shares the room.
#[trial]
fn a_drag_that_ends_without_the_area_changes_no_heights_of_the_next_workspace() {
    for first in [Some(300.0), None] {
        let next = [first, Some(400.0), None];
        let (mut plain, shown) = floor_area(next);
        plain.room(Vec2::new(900.0, 1000.0)).settle();
        let heights = |shown: &ShownViews| shown.borrow().iter().map(|(_, rect, _)| rect.height()).collect::<Vec<_>>();
        let want = heights(&shown);
        assert_eq!(want.len(), 3, "all three groups are drawn");

        let (mut fixture, shown, hosted) = hosted_floor_area([None, Some(500.0), None]);
        fixture.room(Vec2::new(900.0, 700.0)).settle();
        let above = shown.borrow().iter().find(|(panel, _, _)| *panel == 11).expect("the group's view runs").1;
        let grip = Pos2::new(above.center().x, above.bottom());
        let up = Vec2::new(0.0, -100.0);
        fixture.drag_hold_at(grip, up).frame(Vec::new());
        *hosted.borrow_mut() = None;
        fixture.frame(Vec::new()).release_at(grip + up).settle();
        *hosted.borrow_mut() = Some(floor_workspace(next));
        fixture.room(Vec2::new(900.0, 1000.0)).settle();
        assert_eq!(heights(&shown), want, "saved {first:?}");
    }
}

/// The height saved for the group at `index` of the hosted workspace's column.
fn saved_height(hosted: &HostedWorkspace, index: usize) -> Option<f32> {
    end_columns(hosted.borrow().as_ref().expect("the host draws a workspace").layout())[0].groups[index].height
}

/// The middle of the divider under the group of panel 11, the one above the last group.
fn last_grip(shown: &ShownViews) -> Pos2 {
    let above = shown.borrow().iter().find(|(panel, _, _)| *panel == 11).expect("the group's view runs").1;
    Pos2::new(above.center().x, above.bottom())
}

/// The heights a drag showed for the groups that were never resized are saved at its release in the arrangement it ran
/// in alone: another arrangement that replaced it before the release keeps its groups as they are, and so does a group
/// the host gave a height or minimized in the meantime.
#[trial]
fn a_drags_shown_heights_do_not_reach_what_the_host_changed_before_the_release() {
    type Change = fn(&mut Workspace<u32>);
    let changes: [(&str, Change, Option<f32>); 3] = [
        ("a minimized group", |workspace| drop(workspace.apply(Action::set_minimized(10, true), false, |_| Permissions::ALL)), None),
        ("another arrangement", |workspace| workspace.replace(Arc::unwrap_or_clone(floor_workspace([None, Some(250.0), None]))), None),
        ("a height of its own", |workspace| drop(workspace.apply(Action::resize_group(10, Some(150.0)), false, |_| Permissions::ALL)), Some(150.0)),
    ];
    for (name, change, expected) in changes {
        let (mut fixture, shown, hosted) = hosted_floor_area([None, Some(500.0), None]);
        fixture.room(Vec2::new(900.0, 700.0)).settle();
        let (grip, up) = (last_grip(&shown), Vec2::new(0.0, -250.0));
        fixture.drag_hold_at(grip, up);
        change(Arc::make_mut(hosted.borrow_mut().as_mut().expect("the host draws a workspace")));
        fixture.release_at(grip + up).settle();
        assert!(shown.borrow().iter().all(|(_, rect, clip)| clip.contains_rect(*rect)), "{name}: the groups fit: {:?}", shown.borrow());
        assert_eq!(saved_height(&hosted, 0), expected, "{name}");
    }
}

/// The keys move a scrolling column's last divider as the pointer does: when the move ends the scroll, the group above
/// that was never resized keeps the height it showed, so the divider stays where the key put it.
#[trial]
fn a_key_that_ends_a_columns_scroll_keeps_the_groups_heights() {
    let (mut fixture, shown, hosted) = hosted_floor_area([None, Some(500.0), None]);
    fixture.room(Vec2::new(900.0, 700.0)).settle();
    let fits = || shown.borrow().iter().all(|(_, rect, clip)| clip.contains_rect(*rect));
    assert!(!fits(), "the column scrolls: {:?}", shown.borrow());
    focus_last_divider(&mut fixture, &shown);
    let unsized_group = || shown.borrow().iter().find(|(panel, _, _)| *panel == 10).expect("the group's view runs").1.height();
    let before = unsized_group();
    fixture.key(egui::Key::Home, Modifiers::NONE).settle();
    assert!(fits(), "the column no longer scrolls: {:?}", shown.borrow());
    let above = saved_height(&hosted, 1);
    assert!(above.is_some_and(|height| height < 200.0), "the key takes the group above the divider to its minimum: {above:?}");
    assert!((unsized_group() - before).abs() < 1.0, "the group above keeps its height: {} for {before}", unsized_group());
}

/// Tabs to the divider above the last group.
fn focus_last_divider(fixture: &mut Fixture, shown: &ShownViews) {
    let grip = last_grip(shown);
    let focused = |fixture: &Fixture| {
        let node = craft_ui::testing::access::focused_key(fixture.tree());
        fixture.by_role(Role::SPLITTER).into_iter().any(|divider| divider.node == node && divider.rect.expand(1.0).contains(grip))
    };
    for _ in 0..24 {
        if focused(fixture) {
            break;
        }
        fixture.key(egui::Key::Tab, Modifiers::NONE).idle(2);
    }
    assert!(focused(fixture), "Tab reaches the last divider");
}

/// In a column that shows its last group shorter than the height saved for it, a move of the divider above that group
/// saves the shorter height. The group that was never resized does not take a new share of the room then, so the
/// divider stays where the key or the pointer put it.
#[trial]
fn a_divider_above_a_shortened_last_group_stays_where_it_is_put() {
    for keyed in [true, false] {
        let (mut fixture, shown, hosted) = hosted_floor_area([None, Some(300.0), Some(800.0)]);
        fixture.room(Vec2::new(900.0, 700.0)).settle();
        let view = |panel: u32| shown.borrow().iter().find(|(shown, _, _)| *shown == panel).expect("the group's view runs").1;
        assert!(shown.borrow().iter().all(|(_, rect, clip)| clip.contains_rect(*rect)), "the groups fit: {:?}", shown.borrow());
        let (unsized_group, above) = (view(10).height(), view(11).height());
        if keyed {
            focus_last_divider(&mut fixture, &shown);
            // Home would go on to the divider's limit, where the group of panel 10 gives way too.
            fixture.key(egui::Key::PageUp, Modifiers::NONE).settle();
            assert!(view(11).height() < above - 1.0, "the key moves the divider: {} for {above}", view(11).height());
        } else {
            let (grip, up) = (last_grip(&shown), Vec2::new(0.0, -100.0));
            fixture.drag_hold_at(grip, up);
            for _ in 0..8 {
                fixture.frame(Vec::new());
            }
            assert!((view(11).bottom() - (grip.y + up.y)).abs() < 1.0, "the divider is at the pointer: {:?}", view(11));
            fixture.release_at(grip + up).settle();
            assert!((view(11).height() - above - up.y).abs() < 1.0, "the group above it shrinks by the drag: {:?}", view(11));
        }
        assert!((view(10).height() - unsized_group).abs() < 1.0, "keyed {keyed}: {} for {unsized_group}", view(10).height());
        let saved = saved_height(&hosted, 2);
        assert!(saved.is_some_and(|saved| (saved - view(12).height()).abs() < 1.0), "keyed {keyed}: the last group shows {saved:?}");
    }
}

/// Home takes that divider to its limit: every group above it gives way to its minimum, the group that was never resized
/// too, and they stay there while the last group fills the rest.
#[trial]
fn home_on_a_divider_above_a_shortened_last_group_takes_every_group_above_to_its_minimum() {
    let heights = |shown: &ShownViews| {
        [10, 11, 12].map(|panel: u32| shown.borrow().iter().find(|(shown, _, _)| *shown == panel).expect("the group's view runs").1.height())
    };
    // A column too short for its groups scrolls and shows those without a saved height at their minimum.
    let (mut short, short_shown) = floor_area([None; 3]);
    short.room(Vec2::new(900.0, 200.0)).settle();
    let least = heights(&short_shown);
    let (mut fixture, shown, hosted) = hosted_floor_area([None, Some(300.0), Some(800.0)]);
    fixture.room(Vec2::new(900.0, 700.0)).settle();
    let before = heights(&shown);
    focus_last_divider(&mut fixture, &shown);
    fixture.key(egui::Key::Home, Modifiers::NONE).settle();
    let after = heights(&shown);
    for group in [0, 1] {
        assert!(after[group] < before[group] - 1.0, "group {group} gives way: {after:?} for {before:?}");
        assert!((after[group] - least[group]).abs() < 1.0, "group {group} is at its minimum: {after:?} for {least:?}");
    }
    fixture.key(egui::Key::PageUp, Modifiers::NONE).settle();
    assert_eq!(heights(&shown), after, "the divider is at its limit, so another key up moves nothing");
    let given = before[0] + before[1] - after[0] - after[1];
    assert!((after[2] - before[2] - given).abs() < 1.0, "the last group takes what they gave: {after:?} for {before:?}");
    let saved = [0, 1, 2].map(|group| saved_height(&hosted, group));
    let shows = |(saved, shown): (&Option<f32>, &f32)| saved.is_some_and(|saved| (saved - shown).abs() < 1.0);
    assert!(saved.iter().zip(&after).all(shows), "the shown heights are saved: {saved:?} for {after:?}");
}

/// The same drag, back to where it began before the release, saves no height for the group that was never resized.
#[trial]
fn a_drag_and_back_above_a_shortened_last_group_leaves_an_unsized_group_unsized() {
    let (mut fixture, shown, hosted) = hosted_floor_area([None, Some(300.0), Some(800.0)]);
    fixture.room(Vec2::new(900.0, 700.0)).settle();
    let (grip, up) = (last_grip(&shown), Vec2::new(0.0, -100.0));
    fixture.drag_hold_at(grip, up);
    assert_eq!(saved_height(&hosted, 0), None, "the drag has not ended");
    fixture.frame(vec![pointer::moved(grip)]).frame(Vec::new());
    fixture.release_at(grip).settle();
    assert_eq!(saved_height(&hosted, 0), None, "the group still shares the room");
}

/// In a column with room for all its groups, a move of the divider above the last group that leaves the group above the
/// divider taller than its minimum moves no other group above it. A group that was never resized takes no new share of the room, during the drag or at its end, so the
/// divider stays where the pointer or the key put it.
#[trial]
fn a_divider_in_a_column_that_fits_moves_no_other_group() {
    for middle in [None, Some(300.0)] {
        for keyed in [false, true] {
            let (mut fixture, shown, hosted) = hosted_floor_area([None, middle, None]);
            fixture.room(Vec2::new(900.0, 1000.0)).settle();
            let view = |panel: u32| shown.borrow().iter().find(|(shown, _, _)| *shown == panel).expect("the group's view runs").1;
            let (unsized_group, above) = (view(10).height(), view(11).height());
            if keyed {
                focus_last_divider(&mut fixture, &shown);
                // Home would go on to the divider's limit, where the group of panel 10 gives way too.
                fixture.key(egui::Key::PageUp, Modifiers::NONE).settle();
                assert!(view(11).height() < above - 1.0, "{middle:?}: the key moves the divider: {} for {above}", view(11).height());
            } else {
                let (grip, up) = (last_grip(&shown), Vec2::new(0.0, -100.0));
                fixture.drag_hold_at(grip, up).idle(4);
                assert!((view(11).bottom() - (grip.y + up.y)).abs() < 1.0, "{middle:?}: the divider is at the pointer: {:?}", view(11));
                assert!((view(10).height() - unsized_group).abs() < 1.0, "{middle:?}: {} for {unsized_group}", view(10).height());
                assert_eq!(saved_height(&hosted, 0), None, "{middle:?}: the drag has not ended");
                fixture.release_at(grip + up).settle();
                assert!((view(11).height() - above - up.y).abs() < 1.0, "{middle:?}: the group shrinks by the drag: {:?}", view(11));
            }
            assert!((view(10).height() - unsized_group).abs() < 1.0, "{middle:?}, keyed {keyed}: {} for {unsized_group}", view(10).height());
        }
    }
}

/// A drag there that goes back to where it began before the release saves no height for the group that was never resized.
#[trial]
fn a_drag_and_back_in_a_column_that_fits_leaves_an_unsized_group_unsized() {
    let (mut fixture, shown, hosted) = hosted_floor_area([None, Some(300.0), None]);
    fixture.room(Vec2::new(900.0, 1000.0)).settle();
    let grip = last_grip(&shown);
    fixture.drag_hold_at(grip, Vec2::new(0.0, -100.0));
    fixture.frame(vec![pointer::moved(grip)]).frame(Vec::new());
    fixture.release_at(grip).settle();
    assert_eq!(saved_height(&hosted, 0), None, "the group still shares the room");
}

/// A drag along the divider changes no height, so its release saves none, in a window made taller meanwhile too.
#[trial]
fn a_drag_along_a_divider_in_a_column_that_fits_saves_no_height() {
    let (mut fixture, shown, hosted) = hosted_floor_area([None, Some(300.0), None]);
    fixture.room(Vec2::new(900.0, 1000.0)).settle();
    let (grip, along) = (last_grip(&shown), Vec2::new(40.0, 0.0));
    fixture.drag_hold_at(grip, along);
    fixture.room(Vec2::new(900.0, 1200.0)).idle(2);
    fixture.release_at(grip + along).settle();
    assert_eq!([0, 1].map(|group| saved_height(&hosted, group)), [None, Some(300.0)], "no group was resized");
}

/// A column with a group at its most height at each end, and between them the groups of panels 10 and 11 with a saved
/// height of 150 each. In a tall window the group of panel 10 takes the room that the others leave.
fn grown_group_area() -> (Fixture, ShownViews, HostedWorkspace) {
    let (mut fixture, shown, hosted) =
        hosted_column_area(column_workspace([(CAPPED, None), (10, Some(150.0)), (11, Some(150.0)), (CAPPED + 1, None)]));
    fixture.room(Vec2::new(900.0, 1000.0)).settle();
    let grown = shown_heights(&shown)[1];
    assert!(grown > 160.0, "the group of panel 10 is taller than its saved height: {grown}");
    (fixture, shown, hosted)
}

/// The height of each group's view in the last pass, from the top.
fn shown_heights(shown: &ShownViews) -> Vec<f32> {
    shown.borrow().iter().map(|(_, rect, _)| rect.height()).collect()
}

/// A divider moves only the groups beside it where another group is taller than its saved height, because the last group
/// is at its most height: that group does not give the room back pass by pass during the drag, nor at its end, so the
/// divider stays where the pointer or the key put it.
#[trial]
fn a_divider_moves_no_group_that_is_taller_than_its_saved_height() {
    for keyed in [false, true] {
        let (mut fixture, shown, hosted) = grown_group_area();
        let (before, grip, down) = (shown_heights(&shown), last_grip(&shown), Vec2::new(0.0, 30.0));
        if keyed {
            focus_last_divider(&mut fixture, &shown);
            fixture.key(egui::Key::PageDown, Modifiers::NONE);
        } else {
            fixture.drag_hold_at(grip, down).idle(4);
            assert!((last_grip(&shown).y - grip.y - down.y).abs() < 1.0, "the divider is at the pointer: {:?}", shown_heights(&shown));
            assert_eq!(saved_height(&hosted, 1), Some(150.0), "the drag has not ended");
            fixture.release_at(grip + down);
        }
        fixture.settle();
        let after = shown_heights(&shown);
        let moved = after[2] - before[2];
        assert!(moved > 1.0 && (keyed || (moved - down.y).abs() < 1.0), "keyed {keyed}: the group above grows: {before:?} to {after:?}");
        assert!((after[3] - before[3] + moved).abs() < 1.0, "keyed {keyed}: the last group gives the height: {before:?} to {after:?}");
        for group in [0, 1] {
            assert!((after[group] - before[group]).abs() < 1.0, "keyed {keyed}: group {group} stays: {before:?} to {after:?}");
        }
    }
}

/// A drag there that goes back to where it began before the release leaves the height saved for the taller group.
#[trial]
fn a_drag_and_back_leaves_the_saved_height_of_a_taller_group() {
    let (mut fixture, shown, hosted) = grown_group_area();
    let (before, grip) = (shown_heights(&shown), last_grip(&shown));
    fixture.drag_hold_at(grip, Vec2::new(0.0, 30.0)).idle(2);
    fixture.frame(vec![pointer::moved(grip)]).frame(Vec::new());
    fixture.release_at(grip).settle();
    assert_eq!([0, 1].map(|group| saved_height(&hosted, group)), [None, Some(150.0)], "the release saves neither");
    let after = shown_heights(&shown);
    assert!(after.iter().zip(&before).all(|(after, before)| (after - before).abs() < 1.0), "the groups are as before: {before:?} to {after:?}");
}

/// The room of [`compressed_group_area`].
const COMPRESSED_ROOM: Vec2 = Vec2::new(900.0, 500.0);

/// A column with the group of `panel` and its height `saved` on top, and under it the group of panel 11, whose panel asks
/// for more height than the window has, and the last group at its minimum. The top group gives way, so it shows shorter
/// than it does in a tall window.
fn compressed_group_area(panel: u32, saved: f32) -> (Fixture, ShownViews, HostedWorkspace) {
    let (mut fixture, shown, hosted) = hosted_column_area(column_workspace([(panel, Some(saved)), (11, None), (12, None)]));
    fixture.room(Vec2::new(COMPRESSED_ROOM.x, 1000.0)).settle();
    let full = shown_heights(&shown)[0];
    fixture.room(COMPRESSED_ROOM).settle();
    let heights = shown_heights(&shown);
    assert!(heights[0] < full - 12.0, "the group of panel {panel} gives way from {full}: {heights:?}");
    (fixture, shown, hosted)
}

/// A divider moves only the groups beside it where another group shows shorter than its saved height, or than its most
/// height where the saved one is taller: that group does not take its height back during the drag nor at its end. That
/// holds for a short move too, after which the saved height would make the column scroll.
#[trial]
fn a_divider_moves_no_group_that_is_shorter_than_its_saved_height() {
    // The top group's panel and saved height, and how far a drag moves the divider up; `None` moves it by a key.
    for (panel, saved) in [(10, 140.0), (CAPPED, 300.0)] {
        for drag in [Some(10.0), Some(60.0), None] {
            let (mut fixture, shown, hosted) = compressed_group_area(panel, saved);
            let (before, grip) = (shown_heights(&shown), last_grip(&shown));
            if let Some(up) = drag {
                let up = Vec2::new(0.0, -up);
                fixture.drag_hold_at(grip, up).idle(4);
                let held = shown_heights(&shown);
                assert!((held[0] - before[0]).abs() < 1.0, "panel {panel}, {drag:?}: the drag moves the top group: {before:?} to {held:?}");
                assert_eq!(saved_height(&hosted, 0), Some(saved), "panel {panel}, {drag:?}: the drag has not ended");
                fixture.release_at(grip + up);
            } else {
                focus_last_divider(&mut fixture, &shown);
                fixture.key(egui::Key::PageUp, Modifiers::NONE);
            }
            fixture.settle();
            let after = shown_heights(&shown);
            let moved = before[1] - after[1];
            assert!(moved > 1.0 && drag.is_none_or(|up| (moved - up).abs() < 1.0), "panel {panel}, {drag:?}: {before:?} to {after:?}");
            assert!((after[0] - before[0]).abs() < 1.0, "panel {panel}, {drag:?}: the top group stays: {before:?} to {after:?}");
            assert!((after[2] - before[2] - moved).abs() < 1.0, "panel {panel}, {drag:?}: the last group takes the height: {before:?} to {after:?}");
        }
    }
}

/// A window made so short during such a drag that the column scrolls, and tall again before the release, leaves the
/// shorter group at the height it showed.
#[trial]
fn a_scroll_during_a_drag_keeps_the_height_of_a_shorter_group() {
    let (mut fixture, shown, _) = compressed_group_area(10, 140.0);
    let (before, grip, up) = (shown_heights(&shown), last_grip(&shown), Vec2::new(0.0, -60.0));
    let fits = || shown.borrow().iter().all(|(_, rect, clip)| clip.contains_rect(*rect));
    let stays = |step: &str| {
        let heights = shown_heights(&shown);
        assert!((heights[0] - before[0]).abs() < 1.0, "{step}: the top group stays: {before:?} to {heights:?}");
    };
    fixture.drag_hold_at(grip, up).idle(2);
    fixture.room(COMPRESSED_ROOM - Vec2::new(0.0, 90.0)).idle(3);
    assert!(!fits(), "the column scrolls: {:?}", shown.borrow());
    stays("in the short window");
    fixture.room(COMPRESSED_ROOM).idle(3);
    assert!(fits(), "the column no longer scrolls: {:?}", shown.borrow());
    stays("in the tall window");
    fixture.release_at(grip + up).settle();
    stays("after the release");
}

/// Groups that a window made shorter during a drag makes shorter keep those heights when the divider moves on, and at the
/// release: one that was never resized and one that showed at its saved height until then.
#[trial]
fn a_divider_moves_no_group_that_a_shorter_window_squeezed_during_the_drag() {
    let saved = 200.0;
    let (mut fixture, shown, hosted) = hosted_column_area(column_workspace([(10, None), (13, Some(saved)), (11, Some(300.0)), (12, None)]));
    fixture.room(Vec2::new(900.0, 900.0)).settle();
    let (before, grip) = (shown_heights(&shown), last_grip(&shown));
    fixture.drag_hold_at(grip, Vec2::new(0.0, -10.0));
    fixture.room(Vec2::new(900.0, 760.0)).idle(3);
    assert!(shown.borrow().iter().all(|(_, rect, clip)| clip.contains_rect(*rect)), "the column does not scroll: {:?}", shown.borrow());
    let squeezed = shown_heights(&shown);
    for group in [0, 1] {
        assert!(squeezed[group] < before[group] - 2.0, "group {group} gives way: {before:?} to {squeezed:?}");
    }
    let to = last_grip(&shown) - Vec2::new(0.0, 60.0);
    fixture.frame(vec![pointer::moved(to)]).idle(4);
    let stays = |step: &str| {
        let heights = shown_heights(&shown);
        for group in [0, 1] {
            assert!((heights[group] - squeezed[group]).abs() < 1.0, "{step}: group {group} stays: {squeezed:?} to {heights:?}");
        }
        assert!((heights[2] - squeezed[2] + 60.0).abs() < 1.0, "{step}: the group above shrinks by the move: {squeezed:?} to {heights:?}");
    };
    stays("during the drag");
    assert_eq!([0, 1].map(|group| saved_height(&hosted, group)), [None, Some(saved)], "the drag has not ended");
    fixture.release_at(to).settle();
    stays("after the release");
}

/// A group that shows shorter than its saved height when a drag begins, and grows past that height in a window made
/// taller during the drag, keeps the height saved for it at the release.
#[trial]
fn a_group_that_grows_back_during_a_drag_keeps_its_saved_height() {
    let saved = 300.0;
    let (mut fixture, shown, hosted) = hosted_column_area(column_workspace([(11, None), (13, Some(120.0)), (10, Some(saved)), (CAPPED, None)]));
    fixture.room(Vec2::new(900.0, 700.0)).settle();
    let before = shown_heights(&shown);
    assert!(before[2] < saved - 12.0, "the group of panel 10 gives way: {before:?}");
    let (grip, up) = (last_grip(&shown), Vec2::new(0.0, -30.0));
    fixture.drag_hold_at(grip, up).idle(2);
    fixture.room(Vec2::new(900.0, 1000.0)).idle(3);
    let held = shown_heights(&shown);
    assert!(held[2] > saved + 12.0, "the group grows past its saved height: {before:?} to {held:?}");
    assert!((held[0] - before[0] - up.y).abs() < 1.0, "the divider is at the pointer: {before:?} to {held:?}");
    fixture.release_at(grip + up).settle();
    assert_eq!(saved_height(&hosted, 2), Some(saved), "the release saves no height for the group");
    let after = shown_heights(&shown);
    assert_eq!(after.len(), held.len(), "every group shows");
    assert!(after.iter().zip(&held).all(|(after, held)| (after - held).abs() < 1.0), "the release moves nothing: {held:?} to {after:?}");
}

/// In a scrolling column a drag makes the last group taller than its most height only by what the end of the scroll takes
/// back, so the release leaves the divider where the drag showed it.
#[trial]
fn a_scrolled_columns_divider_stops_where_the_release_leaves_it() {
    let room = Vec2::new(900.0, 450.0);
    let (mut fixture, shown, _) = hosted_column_area(column_workspace([(11, Some(400.0)), (CAPPED, None)]));
    fixture.room(room).settle();
    let fits = || shown.borrow().iter().all(|(_, rect, clip)| clip.contains_rect(*rect));
    assert!(!fits(), "the column scrolls: {:?}", shown.borrow());
    let (grip, up) = (last_grip(&shown), Vec2::new(0.0, -250.0));
    fixture.drag_hold_at(grip, up).idle(4);
    let held = last_grip(&shown).y;
    assert!(held < grip.y - 1.0 && held > grip.y + up.y + 1.0, "the divider stops on the way to the pointer: {held} from {}", grip.y);
    fixture.release_at(grip + up).settle();
    assert!(fits(), "the column no longer scrolls: {:?}", shown.borrow());
    assert!((last_grip(&shown).y - held).abs() < 1.0, "the release moves the divider from {held}: {:?}", shown.borrow());
    let foot = shown.borrow().last().map(|(_, rect, _)| rect.bottom());
    assert!(foot.is_some_and(|foot| (foot - room.y).abs() < 1.0), "the last group fills the column: {foot:?}");
}

/// The last move of a quick drag can come in the frame of its release: the divider goes to where the button went up, in
/// a column that fits and in one scrolled to its end, wherever the pointer went after that. A click on it moves nothing.
#[trial]
fn a_divider_takes_the_move_that_comes_with_the_release() {
    for (saved, room, up) in [([None, None, None], 1000.0, -100.0), ([None, Some(500.0), None], 400.0, -60.0)] {
        let (mut fixture, shown, _) = hosted_floor_area(saved);
        fixture.room(Vec2::new(900.0, room)).settle();
        let view = |panel: u32| shown.borrow().iter().find(|(shown, _, _)| *shown == panel).expect("the group's view runs").1;
        fixture.frame(vec![pointer::moved(Pos2::new(view(10).center().x, 200.0))]);
        for _ in 0..12 {
            fixture.frame(vec![pointer::wheel(-200.0)]);
        }
        fixture.settle();
        let (first, above) = (view(10).height(), view(11).height());
        let (grip, up) = (last_grip(&shown), Vec2::new(0.0, up));
        let near = grip + Vec2::new(0.0, 1.0);
        fixture.frame(vec![pointer::moved(grip)]).frame(vec![pointer::press(grip)]).frame(vec![pointer::moved(near), pointer::release(near)]);
        fixture.settle();
        assert!((view(11).height() - above).abs() < 0.1, "room {room}: a click moves nothing: {} for {above}", view(11).height());

        let to = grip + up;
        fixture.advance(1.0).drag_hold_at(grip, up / 2.0);
        fixture.frame(vec![pointer::moved(to), pointer::release(to), pointer::moved(to + up)]).settle();
        assert!((view(11).height() - above - up.y).abs() < 1.0, "room {room}: {} for {}", view(11).height(), above + up.y);
        assert!((view(10).height() - first).abs() < 1.0, "room {room}: the first group keeps its height: {} for {first}", view(10).height());
    }
}

/// A window made shorter during a drag above a shortened last group does not make the column scroll while its groups fit:
/// neither during the drag, whose start needed more height, nor at the release, which leaves out a height that no longer
/// fits.
#[trial]
fn a_window_made_shorter_during_a_drag_starts_no_scroll_while_the_groups_fit() {
    // The room the window shrinks to, how far the divider goes up, and whether the unsized group's height still fits.
    for (room, up, kept) in [(500.0, 150.0, true), (550.0, 10.0, false)] {
        let (mut fixture, shown, hosted) = hosted_floor_area([None, Some(300.0), Some(800.0)]);
        fixture.room(Vec2::new(900.0, 700.0)).settle();
        let unsized_group = shown.borrow().iter().find(|(panel, _, _)| *panel == 10).expect("the group's view runs").1.height();
        let fits = || shown.borrow().iter().all(|(_, rect, clip)| clip.contains_rect(*rect));
        let to = last_grip(&shown) - Vec2::new(0.0, up);
        fixture.drag_hold_at(last_grip(&shown), Vec2::new(0.0, -up));
        fixture.room(Vec2::new(900.0, room)).frame(Vec::new()).frame(Vec::new());
        assert!(fits(), "room {room}: the drag starts no scroll: {:?}", shown.borrow());
        fixture.release_at(to).settle();
        assert!(fits(), "room {room}: the release starts no scroll: {:?}", shown.borrow());
        let saved = saved_height(&hosted, 0);
        assert_eq!(saved.is_some_and(|height| (height - unsized_group).abs() < 1.0), kept, "room {room}: {saved:?} for {unsized_group}");
    }
}

/// A key that moves a divider in the pass that releases a drag ends the drag too: in a window that grew during it, the
/// group that was never resized keeps the height the drag showed.
#[trial]
fn a_key_in_the_pass_of_a_release_keeps_the_heights_the_drag_showed() {
    let (mut fixture, shown, hosted) = hosted_floor_area([None, Some(500.0), None]);
    fixture.room(Vec2::new(900.0, 700.0)).settle();
    // A drag of the divider leaves key focus where it is.
    focus_last_divider(&mut fixture, &shown);
    let unsized_group = shown.borrow().iter().find(|(panel, _, _)| *panel == 10).expect("the group's view runs").1.height();
    let (grip, up) = (last_grip(&shown), Vec2::new(0.0, -100.0));
    fixture.drag_hold_at(grip, up).room(Vec2::new(900.0, 1000.0)).frame(Vec::new()).frame(Vec::new());
    assert_eq!(saved_height(&hosted, 0), None, "the drag has not ended");
    let home = |pressed| egui::Event::Key { key: egui::Key::Home, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    fixture.frame(vec![pointer::release(grip + up), home(true)]).frame(vec![home(false)]).settle();
    let above = saved_height(&hosted, 1);
    assert!(above.is_some_and(|height| height < 200.0), "the key takes the group above the divider to its minimum: {above:?}");
    let saved = saved_height(&hosted, 0);
    assert!(saved.is_some_and(|height| (height - unsized_group).abs() < 1.0), "the drag's height is saved: {saved:?} for {unsized_group}");
}

type SharedWorkspace = Arc<Workspace<u32>>;

/// A dock area over [`FloorSpecs`] that writes its own workspace, and what it reported.
struct RecordedArea {
    fixture: Fixture,
    shown: ShownViews,
    workspace: Rc<RefCell<SharedWorkspace>>,
    /// The events of `DockAreaOutput::edit`, in order.
    edits: Rc<RefCell<Vec<EditEvent<SharedWorkspace>>>>,
    /// The start with every action of `DockAreaOutput::actions` applied in order, as a host that replays them holds it.
    replayed: Rc<RefCell<SharedWorkspace>>,
    /// The inner edge of the dock column in the last pass.
    edge: Rc<Cell<Option<Rect>>>,
}

/// Applies `actions` to `replayed`, which takes every one of them.
fn replay(replayed: &RefCell<SharedWorkspace>, actions: Vec<Action<u32>>) {
    for action in actions {
        Arc::make_mut(&mut replayed.borrow_mut()).apply(action, false, |_| Permissions::ALL).expect("the host's copy takes the action");
    }
}

fn recorded_area(start: &SharedWorkspace, policy: EditPolicy) -> RecordedArea {
    checked_area(start, policy, |_| Validity::Ok)
}

/// The check of a binding on the workspace.
type WorkspaceCheck = fn(&SharedWorkspace) -> Validity<SharedWorkspace>;

fn checked_area(start: &SharedWorkspace, policy: EditPolicy, check: WorkspaceCheck) -> RecordedArea {
    hosted_area(start, Some(policy), check)
}

/// A [`RecordedArea`] bound with `policy` and `check`, or with no policy over a given workspace, whose edits the host
/// applies.
fn hosted_area(start: &SharedWorkspace, policy: Option<EditPolicy>, check: WorkspaceCheck) -> RecordedArea {
    let workspace = Rc::new(RefCell::new(Arc::clone(start)));
    let shown = ShownViews::default();
    let edits: Rc<RefCell<Vec<EditEvent<SharedWorkspace>>>> = Rc::default();
    let edge: Rc<Cell<Option<Rect>>> = Rc::default();
    let replayed = Rc::new(RefCell::new(Arc::clone(start)));
    let (held, recorded, column_edge, copy) = (Rc::clone(&workspace), Rc::clone(&edits), Rc::clone(&edge), Rc::clone(&replayed));
    let mut panels = FloorViews { shown: Rc::clone(&shown), apart: false };
    let specs = Tracked::new(FloorSpecs);
    let mut fixture = Fixture::new(move |ui| {
        panels.shown.borrow_mut().clear();
        let mut workspace = held.borrow().clone();
        let bind = match policy {
            Some(policy) => Bind::bound(&mut workspace).policy(policy).check(check),
            None => Bind::given(Arc::clone(&workspace)),
        };
        let out = DockArea::new("Recorded edits", bind, &specs, &mut panels, DockConfig::default()).show(ui);
        if policy.is_none() {
            for event in &out.edit {
                event.apply(&mut workspace);
            }
        }
        *held.borrow_mut() = workspace;
        recorded.borrow_mut().extend(out.edit);
        replay(&copy, out.actions);
        let is_edge = |kind: &SourceKind<u32>| matches!(kind, SourceKind::Divider(DividerKind::ColumnEdge(_)));
        column_edge.set(out.sources.iter().find(|source| is_edge(&source.kind)).map(|source| source.rect));
    });
    fixture.room(Vec2::new(900.0, 700.0)).settle();
    RecordedArea { fixture, shown, workspace, edits, replayed, edge }
}

/// The `before` and `after` of the only gesture in `events`: one `Begin`, its updates and one `Commit`.
fn only_gesture(events: &[EditEvent<SharedWorkspace>], name: &str) -> (SharedWorkspace, SharedWorkspace) {
    let [EditEvent::Begin { id, .. }, updates @ .., EditEvent::Commit { id: ended, before: Mixed::Same(before), after, .. }] = events else {
        panic!("{name}: one gesture from its begin to its commit: {events:?}")
    };
    assert_eq!(ended, id, "{name}: the commit ends the gesture that began");
    assert!(updates.len() > 1, "{name}: the drag proposes a size as it moves");
    assert!(updates.iter().all(|event| matches!(event, EditEvent::Update { id: update, .. } if update == id)), "{name}: {updates:?}");
    (Arc::clone(before), Arc::clone(after))
}

impl RecordedArea {
    /// The `before` and `after` of the only gesture recorded since the last call ([`only_gesture`]).
    fn gesture(&self, name: &str) -> (SharedWorkspace, SharedWorkspace) {
        only_gesture(&std::mem::take(&mut *self.edits.borrow_mut()), name)
    }

    /// The rect the view of the group of `panel` showed at in the last pass.
    fn view(&self, panel: u32) -> Rect {
        self.shown.borrow().iter().find(|(shown, _, _)| *shown == panel).expect("the group's view runs").1
    }
}

/// A press (`pressed`) or release of the middle button at `pos`, which no divider takes.
fn middle(pos: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button: PointerButton::Middle, pressed, modifiers: Modifiers::NONE }
}

/// The dividers whose drags the area reports as resizes of a dock column, a flyout or an accordion, as
/// [`divider_workspace`] and [`divider_drag`] name them.
const COLUMN_DIVIDERS: [&str; 5] = ["groups", "column edge", "sections", "collapsed column edge", "flyout"];

/// A workspace that shows the divider named `divider`, one of [`COLUMN_DIVIDERS`].
fn divider_workspace(divider: &str) -> SharedWorkspace {
    match divider {
        "sections" => Arc::new(Workspace::new(Layout::new(Some(Node::stack(vec![StackEntry::new(10), StackEntry::new(12)])), Vec::new()))),
        "collapsed column edge" | "flyout" => {
            let column = Column::new(vec![Group::new(vec![10], 0)]).with_iconic(true);
            let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, vec![column]));
            Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))
        }
        _ => with_dock_width(&floor_workspace([None, Some(500.0), None]), 280.0),
    }
}

/// The grip of the divider named `divider` in an area over its [`divider_workspace`], and a drag of it. Opens the flyout
/// first where the divider is its edge.
fn divider_drag(area: &mut RecordedArea, divider: &str) -> (Pos2, Vec2) {
    match divider {
        "groups" => (last_grip(&area.shown), Vec2::new(0.0, -250.0)),
        "column edge" => (area.edge.get().expect("the column shows its edge").center(), Vec2::new(-40.0, 0.0)),
        "flyout" => {
            let tree = area.fixture.tree();
            let named = |node| craft_ui::testing::access::name(tree, node) == Some("Panel 10");
            let icon = area.fixture.by_role(Role::BUTTON).into_iter().find(|button| named(button.node)).expect("the column shows the panel's icon");
            area.fixture.click(&icon).settle();
            area.edits.borrow_mut().clear();
            let flyout = area.view(10);
            (Pos2::new(flyout.center().x, flyout.bottom()), Vec2::new(0.0, 60.0))
        }
        _ => {
            let dividers = area.fixture.by_role(Role::SPLITTER);
            let by = if divider == "sections" { Vec2::new(0.0, 40.0) } else { Vec2::new(-30.0, 0.0) };
            (dividers.last().expect("the area shows the divider").rect.center(), by)
        }
    }
}

/// Escape, or the window losing the focus, ends the drag of a column's, a flyout's or an accordion's divider with a
/// cancel and no edit: every size goes back to the drag's start, also for a host that waits for the commit, applies the
/// edits itself or replays the area's actions, and the release that follows edits nothing.
#[trial]
fn a_canceled_column_divider_drag_goes_back_to_its_start() {
    let cases = [
        (Some(EditPolicy::WriteThrough), CancelReason::Escape),
        (Some(EditPolicy::OnCommit), CancelReason::Escape),
        (None, CancelReason::Escape),
        (Some(EditPolicy::WriteThrough), CancelReason::Blur),
    ];
    for (policy, reason) in cases {
        for divider in COLUMN_DIVIDERS {
            let name = format!("{divider}, {policy:?}, {reason:?}");
            let start = divider_workspace(divider);
            let mut area = hosted_area(&start, policy, |_| Validity::Ok);
            let (grip, by) = divider_drag(&mut area, divider);
            area.fixture.drag_hold_at(grip, by);
            assert_ne!(*area.replayed.borrow(), start, "{name}: the actions follow the drag");
            if reason == CancelReason::Escape {
                area.fixture.key(egui::Key::Escape, Modifiers::NONE);
            } else {
                area.fixture.frame(vec![egui::Event::WindowFocused(false)]);
            }
            area.fixture.release_at(grip + by).settle();
            let events = std::mem::take(&mut *area.edits.borrow_mut());
            let [EditEvent::Begin { id, .. }, updates @ .., EditEvent::Cancel { id: ended, reason: told, before, .. }] = events.as_slice() else {
                panic!("{name}: one gesture from its begin to its cancel: {events:?}")
            };
            assert!(updates.iter().all(|event| matches!(event, EditEvent::Update { id: update, .. } if update == id)), "{name}: {updates:?}");
            assert_eq!(ended, id, "{name}: the cancel ends the gesture that began");
            // A flyout's edge is a resize of its layer, which does not say why it was canceled.
            assert_eq!(*told, if divider == "flyout" { CancelReason::Dismissed } else { reason }, "{name}");
            assert_eq!(*before, Some(Mixed::Same(Arc::clone(&start))), "{name}: the cancel holds the drag's start");
            assert_eq!(*area.workspace.borrow(), start, "{name}");
            assert_eq!(*area.replayed.borrow(), start, "{name}: the actions end where the edit does");
        }
    }
}

/// Escape after a dock command ended the gesture of a drag that is still held edits nothing more: the sizes the gesture
/// committed stay, and the canceled drag saves no heights of its own.
#[trial]
fn escape_after_a_dock_command_ended_a_column_drag_edits_nothing() {
    use craft_ui::docking::DockCommands;
    use craft_ui::runtime::commands::{FireSource, fire};

    for divider in ["groups", "flyout"] {
        let start = divider_workspace(divider);
        let mut area = recorded_area(&start, EditPolicy::WriteThrough);
        let (grip, by) = divider_drag(&mut area, divider);
        area.fixture.drag_hold_at(grip, by);
        assert!(fire(area.fixture.ctx(), DockCommands::ClosePanel, FireSource::Key), "{divider}: a panel can close");
        area.fixture.idle(2);
        let after_command = Arc::clone(&area.workspace.borrow());
        let left = after_command.layout().panels();
        assert_eq!(left.len() + 1, start.layout().panels().len(), "{divider}: a panel closed while the divider was held");
        assert!(left.contains(&&10), "{divider}: the column under the drag stays");
        area.edits.borrow_mut().clear();
        area.fixture.key(egui::Key::Escape, Modifiers::NONE).release_at(grip + by).settle();
        assert_eq!(area.edits.borrow().len(), 0, "{divider}: Escape edits nothing: {:?}", area.edits.borrow());
        assert_eq!(*area.workspace.borrow(), after_command, "{divider}");
    }
}

/// A native dialog that opens during a divider's drag ends the press for the host, not for the user: the drag commits the
/// size it reached.
#[trial]
fn a_native_dialog_during_a_column_divider_drag_commits_it() {
    use craft_ui::runtime::frame::FrameInput;

    let start = divider_workspace("column edge");
    let mut area = recorded_area(&start, EditPolicy::WriteThrough);
    let dialog = Rc::new(Cell::new(false));
    let open = Rc::clone(&dialog);
    area.fixture.app_input(move |_, _| FrameInput::new(RootEnv::new()).external_modal(open.get())).settle();
    let (grip, by) = divider_drag(&mut area, "column edge");
    area.fixture.drag_hold_at(grip, by);
    dialog.set(true);
    area.fixture.idle(2);
    let (before, after) = area.gesture("the dialog opened");
    assert_eq!(before, start, "the commit goes back to the drag's start");
    assert_ne!(after, start, "the drag changed the width");
    assert_eq!(after, *area.workspace.borrow(), "the size the drag reached stays");
}

/// A divider's drag ends at its own release: another button that is still held then neither delays the commit nor the
/// heights the release saves.
#[trial]
fn a_divider_drag_ends_at_its_own_release_while_another_button_is_held() {
    for divider in COLUMN_DIVIDERS {
        let mut area = recorded_area(&divider_workspace(divider), EditPolicy::WriteThrough);
        let (grip, by) = divider_drag(&mut area, divider);
        let started = Arc::clone(&area.workspace.borrow());
        area.fixture.drag_hold_at(grip, by).frame(vec![middle(grip + by, true)]);
        assert!(area.edits.borrow().iter().all(|event| !matches!(event, EditEvent::Commit { .. })), "{divider}: the drag goes on");
        area.fixture.release_at(grip + by).idle(2);
        let (before, after) = area.gesture(divider);
        assert_eq!(before, started, "{divider}: the commit goes back to the drag's start");
        assert_eq!(after, *area.workspace.borrow(), "{divider}: the commit holds what the release saved");
        if divider == "groups" {
            assert!(end_columns(after.layout())[0].groups[0].height.is_some(), "the release saves the height the drag showed");
        }
        area.fixture.frame(vec![middle(grip + by, false)]).settle();
        assert_eq!(area.edits.borrow().len(), 0, "{divider}: the other button's release edits nothing: {:?}", area.edits.borrow());
    }
}

/// A key on a divider is one edit, also while a button is held somewhere else: the held button is no drag of the
/// divider.
#[trial]
fn a_key_on_a_divider_is_one_edit_while_a_button_is_held() {
    let start = floor_workspace([None, Some(500.0), None]);
    let mut area = recorded_area(&start, EditPolicy::WriteThrough);
    focus_last_divider(&mut area.fixture, &area.shown);
    let canvas = Pos2::new(100.0, 300.0);
    area.fixture.frame(vec![pointer::moved(canvas)]).frame(vec![middle(canvas, true)]);
    area.fixture.key(egui::Key::Home, Modifiers::NONE).idle(2);
    {
        let events = area.edits.borrow();
        let [EditEvent::Set { before, after, .. }] = events.as_slice() else { panic!("one edit: {events:?}") };
        assert_eq!(*before, Mixed::Same(Arc::clone(&start)));
        assert_eq!(*after, *area.workspace.borrow());
        assert!(end_columns(after.layout())[0].groups[0].height.is_some(), "the height the move saves is in the edit");
    }
    area.fixture.frame(vec![middle(canvas, false)]).settle();
    assert_eq!(area.edits.borrow().len(), 1, "the button's release edits nothing: {:?}", area.edits.borrow());
}

/// A canvas split in two rows, with panels 13 and 14, beside the dock column of [`floor_workspace`].
fn split_canvas_workspace() -> SharedWorkspace {
    let floor = with_dock_width(&floor_workspace([None, Some(500.0), None]), 280.0);
    let Some(Node::Split { second: dock, .. }) = floor.layout().root.clone() else { panic!("a dock beside the canvas") };
    let canvas = Node::split(Axis::Y, SplitSize::Ratio(0.5), Node::tabs(vec![13], 0), Node::tabs(vec![14], 0));
    Arc::new(Workspace::new(Layout::new(Some(Node::split(Axis::X, SplitSize::Ratio(0.6), canvas, *dock)), Vec::new())))
}

/// The size of the canvas' split in [`split_canvas_workspace`].
fn canvas_split(workspace: &SharedWorkspace) -> SplitSize {
    match workspace.layout().root.as_ref().and_then(|root| node_at(root, &[false])) {
        Some(Node::Split { size, .. }) => *size,
        other => panic!("the canvas stays split: {other:?}"),
    }
}

/// The divider between the two rows of the canvas.
fn canvas_divider(area: &RecordedArea) -> craft_ui::testing::Target {
    let (above, below) = (area.view(13), area.view(14));
    let between = |rect: &Rect| rect.center().y > above.center().y && rect.center().y < below.center().y && rect.center().x < above.right();
    area.fixture.by_role(Role::SPLITTER).into_iter().find(|divider| between(&divider.rect)).expect("a divider between the rows")
}

/// The grip of the divider named `divider` in an area over [`split_canvas_workspace`], and a drag of it.
fn named_divider(area: &RecordedArea, divider: &str) -> (Pos2, Vec2) {
    match divider {
        "groups" => (last_grip(&area.shown), Vec2::new(0.0, -100.0)),
        "column edge" => (area.edge.get().expect("the column shows its edge").center(), Vec2::new(-40.0, 0.0)),
        _ => (canvas_divider(area).center(), Vec2::new(0.0, 60.0)),
    }
}

/// A drag whose commit the binding's check refuses also goes back for a host that replays the area's actions, whether or
/// not the binding took the sizes of the drag as it moved.
#[trial]
fn a_refused_divider_drag_gives_its_actions_back() {
    let start = split_canvas_workspace();
    for policy in [EditPolicy::WriteThrough, EditPolicy::OnCommit] {
        for divider in ["groups", "column edge", "split"] {
            let mut area = checked_area(&start, policy, |_| Validity::Refuse(Message::new("The sizes stay")));
            let (grip, by) = named_divider(&area, divider);
            area.fixture.drag_hold_at(grip, by);
            assert_ne!(*area.replayed.borrow(), start, "{policy:?}, {divider}: the actions follow the drag");
            area.fixture.release_at(grip + by).settle();
            let last = area.edits.borrow().last().cloned();
            assert!(matches!(last, Some(EditEvent::Cancel { reason: CancelReason::Refused, .. })), "{policy:?}, {divider}: {last:?}");
            assert_eq!(*area.workspace.borrow(), start, "{policy:?}, {divider}");
            assert_eq!(*area.replayed.borrow(), start, "{policy:?}, {divider}: the actions end where the edit does");
        }
    }
}

/// Escape ends the drag of a split's divider before its release and takes its size back, also for a host that replays
/// the area's actions.
#[trial]
fn escape_during_a_split_drag_gives_its_actions_back() {
    let start = split_canvas_workspace();
    for policy in [EditPolicy::WriteThrough, EditPolicy::OnCommit] {
        let mut area = recorded_area(&start, policy);
        let (grip, by) = named_divider(&area, "split");
        area.fixture.drag_hold_at(grip, by);
        assert_ne!(*area.replayed.borrow(), start, "{policy:?}: the actions follow the drag");
        area.fixture.key(egui::Key::Escape, Modifiers::NONE);
        let last = area.edits.borrow().last().cloned();
        assert!(matches!(last, Some(EditEvent::Cancel { .. })), "{policy:?}: Escape ends the drag: {last:?}");
        area.fixture.release_at(grip + by).settle();
        assert_eq!(*area.workspace.borrow(), start, "{policy:?}");
        assert_eq!(*area.replayed.borrow(), start, "{policy:?}: the actions end where the edit does");
    }
}

/// A split's divider follows the pointer also for a host that takes only the commit: the drag ends at the size it ends at
/// where the host takes each update, however many passes it is held.
#[trial]
fn a_split_drag_reaches_the_same_size_when_only_its_commit_is_taken() {
    let start = split_canvas_workspace();
    let [through, committed] = [EditPolicy::WriteThrough, EditPolicy::OnCommit].map(|policy| {
        let mut area = recorded_area(&start, policy);
        let (grip, by) = named_divider(&area, "split");
        area.fixture.drag_hold_at(grip, by).idle(3).release_at(grip + by).settle();
        let reached = canvas_split(&area.workspace.borrow());
        let SplitSize::Ratio(share) = reached else { panic!("{policy:?}: the split keeps its unit: {reached:?}") };
        share
    });
    assert!(through > 0.55, "the drag moves the divider: {through}");
    assert!((through - committed).abs() < 0.001, "{through} with every update, {committed} with the commit alone");
}

/// The actions of a split's drag name only the splits it resizes: a host's edit of another split during the drag is not
/// reported back.
#[trial]
fn a_split_drag_reports_no_split_the_host_resized() {
    let start = split_canvas_workspace();
    for policy in [EditPolicy::WriteThrough, EditPolicy::OnCommit] {
        let mut area = recorded_area(&start, policy);
        let (grip, by) = named_divider(&area, "split");
        area.fixture.drag_hold_at(grip, by);
        let share = |workspace: &SharedWorkspace| match workspace.layout().root {
            Some(Node::Split { size, .. }) => size,
            _ => panic!("the root stays split"),
        };
        // The host's copy of the actions does not hear of the edit, so it shows whether an action names that split.
        let resize = Action::resize_split(Vec::new(), SplitSize::Ratio(0.7));
        Arc::make_mut(&mut *area.workspace.borrow_mut()).apply(resize, false, |_| Permissions::ALL).expect("the root's split resizes");
        area.fixture.frame(vec![pointer::moved(grip + by * 0.5)]).release_at(grip + by * 0.5).settle();
        assert_eq!(share(&area.workspace.borrow()), SplitSize::Ratio(0.7), "{policy:?}: the host's edit stays");
        assert_eq!(share(&area.replayed.borrow()), share(&start), "{policy:?}: no action names the split the host resized");
        assert_eq!(canvas_split(&area.replayed.borrow()), canvas_split(&area.workspace.borrow()), "{policy:?}: the actions end where the host is");
    }
}

/// A refused drag also goes back for a host that replays the area's actions when the host edits its workspace in the
/// pass of the release.
#[trial]
fn a_refused_divider_drag_gives_its_actions_back_beside_the_hosts_edit() {
    let start = split_canvas_workspace();
    let mut area = checked_area(&start, EditPolicy::OnCommit, |_| Validity::Refuse(Message::new("The sizes stay")));
    let (grip, by) = (last_grip(&area.shown), Vec2::new(0.0, -100.0));
    area.fixture.drag_hold_at(grip, by);
    assert_ne!(*area.replayed.borrow(), start, "the actions follow the drag");
    for workspace in [&area.workspace, &area.replayed] {
        let minimize = Action::set_minimized(10, true);
        Arc::make_mut(&mut *workspace.borrow_mut()).apply(minimize, false, |_| Permissions::ALL).expect("the group minimizes");
    }
    let edited = Arc::clone(&area.workspace.borrow());
    area.fixture.release_at(grip + by).settle();
    let last = area.edits.borrow().last().cloned();
    assert!(matches!(last, Some(EditEvent::Cancel { reason: CancelReason::Refused, .. })), "{last:?}");
    assert_eq!(*area.workspace.borrow(), edited, "the host's edit stays");
    assert_eq!(*area.replayed.borrow(), edited, "the actions take back the drag alone");
}

/// A column whose width the user never set shows at the width it had, for a host that replays the actions of a refused
/// drag: no action takes a width back.
#[trial]
fn a_refused_drag_of_an_unsized_column_replays_to_the_width_it_showed() {
    let start = floor_workspace([None, Some(500.0), None]);
    let mut area = checked_area(&start, EditPolicy::WriteThrough, |_| Validity::Refuse(Message::new("The sizes stay")));
    let (shown, edge) = (area.view(11).width(), area.edge.get().expect("the column shows its edge").center());
    area.fixture.drag_at(edge, Vec2::new(-40.0, 0.0)).settle();
    assert_eq!(*area.workspace.borrow(), start);
    let replayed = Arc::clone(&area.replayed.borrow());
    let copy = recorded_area(&replayed, EditPolicy::WriteThrough);
    assert!((copy.view(11).width() - shown).abs() < 1.0, "the copy shows the column as it was: {} for {shown}", copy.view(11).width());
}

/// A split's change that the binding's check refuses does not reach the divider drag of a column that runs in the same
/// pass.
#[trial]
fn a_refused_split_change_reaches_no_column_drag_of_its_pass() {
    let start = split_canvas_workspace();
    let check = |workspace: &SharedWorkspace| {
        if canvas_split(workspace) == SplitSize::Ratio(0.5) { Validity::Ok } else { Validity::Refuse(Message::new("The rows keep their share")) }
    };
    let mut area = checked_area(&start, EditPolicy::OnCommit, check);
    let divider = canvas_divider(&area);
    for _ in 0..24 {
        if craft_ui::testing::access::focused_key(area.fixture.tree()) == divider.node {
            break;
        }
        area.fixture.key(egui::Key::Tab, Modifiers::NONE).idle(2);
    }
    assert_eq!(craft_ui::testing::access::focused_key(area.fixture.tree()), divider.node, "Tab reaches the rows' divider");
    let (grip, by) = (last_grip(&area.shown), Vec2::new(0.0, -100.0));
    area.fixture.drag_hold_at(grip, by);
    let key = |pressed| egui::Event::Key { key: egui::Key::ArrowDown, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    let to = grip + by - Vec2::new(0.0, 20.0);
    area.fixture.frame(vec![pointer::moved(to), key(true)]).frame(vec![key(false)]);
    area.fixture.release_at(to).settle();
    {
        let events = area.edits.borrow();
        let splits: Vec<SplitSize> = events.iter().filter_map(EditEvent::landed).map(canvas_split).collect();
        assert!(splits.len() > 2, "the column's drag proposes its sizes: {events:?}");
        assert!(splits.iter().all(|split| *split == SplitSize::Ratio(0.5)), "no edit carries the refused split: {splits:?}");
    }
    let (before, after) = area.gesture("the column's drag");
    assert_eq!(before, start);
    assert_eq!(after, *area.workspace.borrow());
    assert_eq!(canvas_split(&area.replayed.borrow()), SplitSize::Ratio(0.5), "no action resizes the split");
}

/// The area reports an action's edit as the binding's check left it: nothing for one it refuses, and the value it gave
/// in place of another.
#[trial]
fn an_actions_edit_is_reported_as_the_check_left_it() {
    use craft_ui::docking::DockCommands;
    use craft_ui::runtime::commands::{FireSource, fire};

    let start = with_dock_width(&floor_workspace([None, Some(500.0), None]), 280.0);
    let whole = |workspace: &SharedWorkspace| workspace.layout().panels().len() == 4;
    assert!(whole(&start), "the workspace shows four panels");

    let mut refused = checked_area(&start, EditPolicy::WriteThrough, |workspace| {
        if workspace.layout().panels().len() == 4 { Validity::Ok } else { Validity::Refuse(Message::new("Every panel stays")) }
    });
    assert!(fire(refused.fixture.ctx(), DockCommands::ClosePanel, FireSource::Key), "a panel can close");
    refused.fixture.settle();
    assert_eq!(*refused.workspace.borrow(), start);
    assert_eq!(refused.edits.borrow().len(), 0, "a refused action is no edit: {:?}", refused.edits.borrow());
    assert_eq!(*refused.replayed.borrow(), start, "nor an action");

    // The check answers the closed canvas with a workspace whose column is wider.
    let mut fixed = checked_area(&start, EditPolicy::WriteThrough, |workspace| {
        if workspace.layout().panels().len() == 4 { Validity::Ok } else { Validity::Fix(with_dock_width(workspace, 320.0)) }
    });
    assert!(fire(fixed.fixture.ctx(), DockCommands::ClosePanel, FireSource::Key), "a panel can close");
    fixed.fixture.settle();
    let events = fixed.edits.borrow();
    let [EditEvent::Set { after, .. }] = events.as_slice() else { panic!("one edit: {events:?}") };
    assert!(!whole(after), "the panel closed");
    assert_eq!(*after, *fixed.workspace.borrow(), "the edit holds what the binding holds");
    drop(events);

    // The check answers with a workspace built anew, which knows nothing of the windows the area showed before.
    let mut shown = Arc::clone(&start);
    Arc::make_mut(&mut shown).raise_window_floor(500);
    let mut anew = checked_area(&shown, EditPolicy::WriteThrough, |workspace| {
        let layout = workspace.layout();
        if layout.panels().len() == 4 { Validity::Ok } else { Validity::Fix(Arc::new(Workspace::new(Layout::new(layout.root.clone(), Vec::new())))) }
    });
    assert!(fire(anew.fixture.ctx(), DockCommands::ClosePanel, FireSource::Key), "a panel can close");
    anew.fixture.settle();
    assert_eq!(anew.workspace.borrow().layout().window_floor(), 500, "a new window takes no id the area has shown");
}

/// A dock area that shows only a floating window, and what it reported.
struct RecordedWindow {
    fixture: Fixture,
    workspace: Rc<RefCell<SharedWorkspace>>,
    edits: Rc<RefCell<Vec<EditEvent<SharedWorkspace>>>>,
    /// As [`RecordedArea::replayed`].
    replayed: Rc<RefCell<SharedWorkspace>>,
    /// The grip on the window's right side in the last pass.
    grip: Rc<Cell<Option<Rect>>>,
    /// Whether the host hides the window.
    hidden: Rc<Cell<bool>>,
}

/// An area showing `column` in a floating window over [`Tools`], bound with `policy`.
fn recorded_window(column: Column<u32>, policy: EditPolicy) -> RecordedWindow {
    hosted_window(column, Some(policy))
}

/// A [`RecordedWindow`] bound with `policy`, or with none over a given workspace, whose edits the host applies.
fn hosted_window(column: Column<u32>, policy: Option<EditPolicy>) -> RecordedWindow {
    let at = Rect::from_min_size(Pos2::new(200.0, 80.0), Vec2::new(100.0, 100.0));
    let start = Arc::new(Workspace::new(Layout::new(None, vec![Floating::new(100, column, at)])));
    let (workspace, replayed) = (Rc::new(RefCell::new(Arc::clone(&start))), Rc::new(RefCell::new(start)));
    let edits: Rc<RefCell<Vec<EditEvent<SharedWorkspace>>>> = Rc::default();
    let grip: Rc<Cell<Option<Rect>>> = Rc::default();
    let (held, recorded, copy, right) = (Rc::clone(&workspace), Rc::clone(&edits), Rc::clone(&replayed), Rc::clone(&grip));
    let hidden: Rc<Cell<bool>> = Rc::default();
    let hides = Rc::clone(&hidden);
    let specs = Tracked::new(Tools);
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        let hide = if hides.get() { HidePanels::All } else { HidePanels::None };
        let bind = match policy {
            Some(policy) => Bind::bound(&mut workspace).policy(policy),
            None => Bind::given(Arc::clone(&workspace)),
        };
        let out = DockArea::new("Recorded window", bind, &specs, &mut Tools, DockConfig::default()).hide(hide).show(ui);
        if policy.is_none() {
            for event in &out.edit {
                event.apply(&mut workspace);
            }
        }
        *held.borrow_mut() = workspace;
        recorded.borrow_mut().extend(out.edit);
        replay(&copy, out.actions);
        let is_right = |kind: &SourceKind<u32>| matches!(kind, SourceKind::WindowResize(_, ResizeEdge::Right));
        right.set(out.sources.iter().find(|source| is_right(&source.kind)).map(|source| source.rect));
    });
    fixture.settle();
    edits.borrow_mut().clear();
    RecordedWindow { fixture, workspace, edits, replayed, grip, hidden }
}

/// A resize of a floating window that also sets its column's steps, or the width of its collapsed column, is one
/// gesture with both: an undo history gets one step, and Escape takes both back. The actions do the same when the
/// binding takes only the commit.
#[trial]
fn a_window_resize_that_sizes_its_column_is_one_gesture() {
    type Size = fn(&Column<u32>) -> Option<f32>;
    let stepped = Column::new(vec![Group::new(vec![TOOLS], 0)]).with_steps(1);
    let collapsed = Column::new(vec![Group::new(vec![1], 0)]).with_iconic(true);
    let cases: [(&str, Column<u32>, Size, f32); 2] = [
        ("steps", stepped, |column| column.steps.map(f32::from), 1.5 * (grid().width(2) - grid().width(1))),
        ("collapsed width", collapsed, |column| column.iconic_width, 40.0),
    ];
    let bound = |policy: EditPolicy| cases.clone().map(|(name, column, size_of, by)| (format!("{name}, {policy:?}"), column, size_of, by, policy));
    for (name, column, size_of, by, policy) in [bound(EditPolicy::WriteThrough), bound(EditPolicy::OnCommit)].concat() {
        let name = name.as_str();
        let size = |workspace: &SharedWorkspace| size_of(&workspace.layout().floating[0].column);
        let mut window = recorded_window(column, policy);
        let start = Arc::clone(&window.workspace.borrow());
        let grip = window.grip.get().expect("the window shows its right grip").center();
        let by = Vec2::new(by, 0.0);

        let side = right_side(&window);
        window.fixture.drag_hold_at(grip, by).idle(1);
        assert_ne!(size(&window.replayed.borrow()), size(&start), "{name}: the drag sizes the column as it moves");
        assert!(right_side(&window) > side + 1.0, "{name}: the window shows the size the drag reached");
        window.fixture.key(egui::Key::Escape, Modifiers::NONE).release_at(grip + by).settle();
        let canceled = std::mem::take(&mut *window.edits.borrow_mut());
        let [EditEvent::Begin { .. }, .., EditEvent::Cancel { .. }] = canceled.as_slice() else { panic!("{name}: one gesture: {canceled:?}") };
        assert!(!canceled.iter().any(|event| matches!(event, EditEvent::Set { .. })), "{name}: no edit stands beside the gesture: {canceled:?}");
        assert_eq!(*window.workspace.borrow(), start, "{name}: Escape takes the size back");
        assert_eq!(*window.replayed.borrow(), start, "{name}: and so do the actions");

        window.fixture.drag_hold_at(grip, by).release_at(grip + by).settle();
        let (before, after) = only_gesture(&std::mem::take(&mut *window.edits.borrow_mut()), name);
        assert_eq!(before, start, "{name}: the commit goes back to the drag's start");
        assert_eq!(after, *window.workspace.borrow(), "{name}");
        assert!(size(&after) > size(&before), "{name}: the commit holds the column's size: {:?}", size(&after));
        assert_eq!(*window.replayed.borrow(), after, "{name}: the actions make the same change");
    }
}

/// A window that the host hides while it is resized goes back to where the resize began, also for a host that replays
/// the area's actions.
#[trial]
fn a_window_hidden_during_its_resize_gives_its_actions_back() {
    for policy in [EditPolicy::WriteThrough, EditPolicy::OnCommit] {
        let collapsed = Column::new(vec![Group::new(vec![1], 0)]).with_iconic(true);
        let mut window = recorded_window(collapsed, policy);
        let start = Arc::clone(&window.workspace.borrow());
        let grip = window.grip.get().expect("the window shows its right grip").center();
        let by = Vec2::new(40.0, 0.0);
        window.fixture.drag_hold_at(grip, by);
        assert_ne!(*window.replayed.borrow(), start, "{policy:?}: the actions follow the drag");
        window.hidden.set(true);
        window.fixture.release_at(grip + by).settle();
        let last = window.edits.borrow().last().cloned();
        assert!(matches!(last, Some(EditEvent::Cancel { reason: CancelReason::Removed, .. })), "{policy:?}: {last:?}");
        assert_eq!(*window.workspace.borrow(), start, "{policy:?}");
        assert_eq!(*window.replayed.borrow(), start, "{policy:?}: the actions end where the edit does");
    }
}

/// Escape gives a resized window its column's width back also after the panel the resize was named by left the window. The
/// column that panel went to keeps its own width.
#[trial]
fn a_canceled_window_resize_sizes_its_own_window_after_a_panel_left_it() {
    let collapsed = Column::new(vec![Group::new(vec![1, 2], 0)]).with_iconic(true);
    let mut window = recorded_window(collapsed, EditPolicy::WriteThrough);
    let grip = window.grip.get().expect("the window shows its right grip").center();
    let by = Vec2::new(40.0, 0.0);
    window.fixture.drag_hold_at(grip, by);
    let away = Rect::from_min_size(Pos2::new(500.0, 300.0), Vec2::splat(100.0));
    let widths = |workspace: &RefCell<SharedWorkspace>| {
        let width = |panel: u32| {
            let workspace = workspace.borrow();
            let holds = workspace.layout().floating.iter().find(|window| window.contains(&panel)).expect("the panel floats");
            holds.column.iconic_width
        };
        [width(1), width(2)]
    };
    for workspace in [&window.workspace, &window.replayed] {
        let mut workspace = workspace.borrow_mut();
        let next = Arc::make_mut(&mut workspace);
        next.apply(Action::float(1, away), false, |_| Permissions::ALL).expect("the panel floats on its own");
        next.apply(Action::resize_iconic(1, Some(90.0)), false, |_| Permissions::ALL).expect("its column takes a width");
    }
    window.fixture.settle();
    let [moved, resized] = widths(&window.workspace);
    assert_eq!(moved, Some(90.0), "the panel's own column");
    assert_ne!(resized, None, "the drag sized the window's column");
    window.fixture.key(egui::Key::Escape, Modifiers::NONE).release_at(grip + by).settle();
    assert_eq!(widths(&window.workspace), [Some(90.0), None], "Escape takes back only the width of the resized window");
    assert_eq!(widths(&window.replayed), [Some(90.0), None], "and so do the actions");
}

/// A dock action during a window's resize follows the resize's commit, so the workspace it is built on holds the size the
/// resize has reached, also for a host that takes only commits, and an undo history gets a step for each. The resize goes
/// on as another gesture, whose Escape takes back only its own part.
#[trial]
fn a_dock_action_during_a_window_resize_follows_its_commit() {
    use craft_ui::docking::DockCommands;
    use craft_ui::runtime::commands::{FireSource, fire};

    let bound = |policy| [(policy, false), (policy, true)];
    for (policy, moves) in [bound(EditPolicy::WriteThrough), bound(EditPolicy::OnCommit)].concat() {
        let name = format!("{policy:?}, the pointer moves: {moves}");
        let width = |workspace: &SharedWorkspace| workspace.layout().floating[0].column.iconic_width;
        let collapsed = Column::new(vec![Group::new(vec![1, 2], 0)]).with_iconic(true);
        let mut window = recorded_window(collapsed, policy);
        let start = Arc::clone(&window.workspace.borrow());
        let grip = window.grip.get().expect("the window shows its right grip").center();
        let by = Vec2::new(40.0, 0.0);
        window.fixture.drag_hold_at(grip, by);
        assert!(fire(window.fixture.ctx(), DockCommands::ClosePanel, FireSource::Key), "{name}: a panel can close");
        let to = if moves { grip + by + Vec2::new(10.0, 0.0) } else { grip + by };
        window.fixture.frame(if moves { vec![pointer::moved(to)] } else { Vec::new() }).idle(2);

        let events = std::mem::take(&mut *window.edits.borrow_mut());
        let [gesture @ .., EditEvent::Set { before, after, .. }] = events.as_slice() else { panic!("{name}: the action comes last: {events:?}") };
        let (began, reached) = only_gesture(gesture, &name);
        assert_eq!(began, start, "{name}: the commit goes back to the resize's start");
        assert!(width(&reached).is_some(), "{name}: the commit holds the width");
        assert_eq!(*before, Mixed::Same(Arc::clone(&reached)), "{name}: the action starts from what the resize reached");
        assert_eq!(width(after), width(&reached), "{name}: the action keeps the width");
        assert_eq!(after.layout().panels().len(), 1, "{name}: a panel closed");
        assert_eq!(*window.workspace.borrow(), *after, "{name}: the workspace holds both");
        assert_eq!(*window.replayed.borrow(), *after, "{name}: and so do the actions");

        // The button is still down.
        let further = to + Vec2::new(20.0, 0.0);
        window.fixture.frame(vec![pointer::moved(further)]);
        assert!(width(&window.replayed.borrow()) > width(after), "{name}: the resize goes on");
        window.fixture.key(egui::Key::Escape, Modifiers::NONE).release_at(further).settle();
        assert_eq!(*window.workspace.borrow(), *after, "{name}: Escape goes back to the action");
        assert_eq!(*window.replayed.borrow(), *after, "{name}: and so do the actions");
    }
}

/// A resize by keys reports nothing between two keys, and a dock action that runs then still follows its commit.
#[trial]
fn a_dock_action_during_a_window_resize_by_keys_follows_its_commit() {
    use craft_ui::docking::DockCommands;
    use craft_ui::runtime::commands::{FireSource, WindowCommand, fire};

    for policy in [EditPolicy::WriteThrough, EditPolicy::OnCommit] {
        let name = format!("{policy:?}");
        let mut window = recorded_window(Column::new(vec![Group::new(vec![1, 2], 0)]), policy);
        let start = Arc::clone(&window.workspace.borrow());
        let wide = |workspace: &SharedWorkspace| workspace.layout().floating[0].rect.width();
        window.fixture.key(egui::Key::Tab, Modifiers::NONE).idle(2);
        assert!(fire(window.fixture.ctx(), WindowCommand::Size, FireSource::Menu), "{name}: the window sizes by keys");
        window.fixture.idle(2);
        for _ in 0..3 {
            window.fixture.key(egui::Key::ArrowRight, Modifiers::NONE).idle(1);
        }
        assert!(wide(&window.replayed.borrow()) > wide(&start), "{name}: the keys size the window");
        assert!(fire(window.fixture.ctx(), DockCommands::ClosePanel, FireSource::Key), "{name}: a panel can close");
        window.fixture.idle(2);

        let events = std::mem::take(&mut *window.edits.borrow_mut());
        let [gesture @ .., EditEvent::Set { before, after, .. }] = events.as_slice() else { panic!("{name}: the action comes last: {events:?}") };
        let (began, reached) = only_gesture(gesture, &name);
        assert_eq!(began, start, "{name}: the commit goes back to the resize's start");
        assert!(wide(&reached) > wide(&start), "{name}: the commit holds the width");
        assert_eq!(*before, Mixed::Same(Arc::clone(&reached)), "{name}: the action starts from what the resize reached");
        assert_eq!(after.layout().panels().len(), 1, "{name}: a panel closed");
        assert_eq!(*window.workspace.borrow(), *after, "{name}: the workspace holds both");
        assert_eq!(*window.replayed.borrow(), *after, "{name}: and so do the actions");
    }
}

/// Enter after a dock action ended a resize by keys edits nothing, and after another arrow key it commits that key's change
/// alone.
#[trial]
fn enter_after_a_dock_action_ended_a_window_resize_by_keys_edits_only_what_changed_since() {
    use craft_ui::docking::DockCommands;
    use craft_ui::runtime::commands::{FireSource, WindowCommand, fire};

    let bound = |policy| [(policy, false), (policy, true)];
    for (policy, further) in [bound(EditPolicy::WriteThrough), bound(EditPolicy::OnCommit)].concat() {
        let name = format!("{policy:?}, another arrow: {further}");
        let mut window = recorded_window(Column::new(vec![Group::new(vec![1, 2], 0)]), policy);
        let wide = |workspace: &SharedWorkspace| workspace.layout().floating[0].rect.width();
        window.fixture.key(egui::Key::Tab, Modifiers::NONE).idle(2);
        assert!(fire(window.fixture.ctx(), WindowCommand::Size, FireSource::Menu), "{name}: the window sizes by keys");
        window.fixture.idle(2).key(egui::Key::ArrowRight, Modifiers::NONE).idle(1);
        assert!(fire(window.fixture.ctx(), DockCommands::ClosePanel, FireSource::Key), "{name}: a panel can close");
        window.fixture.idle(2);
        let closed = Arc::clone(&window.workspace.borrow());
        assert_eq!(closed.layout().panels().len(), 1, "{name}: a panel closed");
        window.edits.borrow_mut().clear();

        if further {
            window.fixture.key(egui::Key::ArrowRight, Modifiers::NONE).idle(1);
        }
        window.fixture.key(egui::Key::Enter, Modifiers::NONE).idle(2);
        let events = std::mem::take(&mut *window.edits.borrow_mut());
        if further {
            let [EditEvent::Begin { id, .. }, EditEvent::Update { .. }, EditEvent::Commit { id: ended, before, after, .. }] = events.as_slice()
            else {
                panic!("{name}: the arrow begins another gesture, which Enter commits: {events:?}")
            };
            assert_eq!((ended, before), (id, &Mixed::Same(Arc::clone(&closed))), "{name}");
            assert!(wide(after) > wide(&closed), "{name}: the arrow widens the window: {events:?}");
            assert_eq!(*window.workspace.borrow(), *after, "{name}");
        } else {
            assert_eq!(events.len(), 0, "{name}: {events:?}");
            assert_eq!(*window.workspace.borrow(), closed, "{name}");
        }
        assert_eq!(*window.replayed.borrow(), *window.workspace.borrow(), "{name}: the actions end where the edits do");
    }
}

/// The right end of the window's right grip, which moves with the window's right side.
fn right_side(window: &RecordedWindow) -> f32 {
    window.grip.get().expect("the window shows its right grip").right()
}

/// Starts `command` for the window by its keys.
fn start_keys(window: &mut RecordedWindow, command: craft_ui::runtime::commands::WindowCommand) {
    use craft_ui::runtime::commands::{FireSource, fire};

    window.fixture.key(egui::Key::Tab, Modifiers::NONE).idle(2);
    assert!(fire(window.fixture.ctx(), command, FireSource::Menu), "the window takes the command");
    window.fixture.idle(2);
}

/// Each arrow key of a window's move or resize starts from where the one before left the window, which shows there, and
/// Enter commits them all: also when the binding takes only the commit.
#[trial]
fn the_arrows_of_a_window_move_or_resize_add_up_with_each_binding() {
    use craft_ui::runtime::commands::WindowCommand;

    let plain = Column::new(vec![Group::new(vec![1, 2], 0)]);
    let collapsed = plain.clone().with_iconic(true);
    let cases = [
        ("resize", WindowCommand::Size, plain.clone()),
        ("move", WindowCommand::Move, plain),
        ("resize of a collapsed window", WindowCommand::Size, collapsed),
    ];
    for (what, command, column) in cases {
        let ends = [Some(EditPolicy::WriteThrough), Some(EditPolicy::OnCommit), None].map(|policy| {
            let name = format!("{what}, {policy:?}");
            let mut window = hosted_window(column.clone(), policy);
            let start = Arc::clone(&window.workspace.borrow());
            start_keys(&mut window, command);
            let mut side = right_side(&window);
            let steps = [(); 3].map(|()| {
                window.fixture.key(egui::Key::ArrowRight, Modifiers::NONE).idle(1);
                let step = right_side(&window) - side;
                side += step;
                step
            });
            assert!(steps[0] > 0.5, "{name}: the first arrow moves the window's side: {steps:?}");
            assert!(steps.iter().all(|step| (step - steps[0]).abs() < 0.1), "{name}: each arrow adds the same step: {steps:?}");
            window.fixture.key(egui::Key::Enter, Modifiers::NONE).idle(2);
            assert!((right_side(&window) - side).abs() < 0.1, "{name}: Enter keeps the window where the keys left it");

            let (before, after) = only_gesture(&std::mem::take(&mut *window.edits.borrow_mut()), &name);
            assert_eq!(before, start, "{name}: the commit goes back to the start");
            assert_eq!(after, *window.workspace.borrow(), "{name}");
            assert_eq!(after, *window.replayed.borrow(), "{name}: the actions make the same change");
            after
        });
        let [through, committed, given] = ends;
        assert_eq!(committed, through, "{what}: a binding that takes only the commit ends at the same place");
        assert_eq!(given, through, "{what}: and so does a given workspace");
    }
}

/// Escape after the arrows of a window's resize shows the window at its start again, also when the binding never held the
/// steps.
#[trial]
fn escape_takes_back_every_arrow_of_a_window_resize() {
    use craft_ui::runtime::commands::WindowCommand;

    for policy in [Some(EditPolicy::WriteThrough), Some(EditPolicy::OnCommit), None] {
        let mut window = hosted_window(Column::new(vec![Group::new(vec![1, 2], 0)]), policy);
        let (start, side) = (Arc::clone(&window.workspace.borrow()), right_side(&window));
        start_keys(&mut window, WindowCommand::Size);
        for _ in 0..2 {
            window.fixture.key(egui::Key::ArrowRight, Modifiers::NONE).idle(1);
        }
        assert!(right_side(&window) > side + 0.5, "{policy:?}: the window shows the size the keys gave it");
        window.fixture.key(egui::Key::Escape, Modifiers::NONE).idle(2);
        assert!((right_side(&window) - side).abs() < 0.1, "{policy:?}: the window shows its first size");
        let last = window.edits.borrow().last().cloned();
        assert!(matches!(last, Some(EditEvent::Cancel { reason: CancelReason::Dismissed, .. })), "{policy:?}: {last:?}");
        assert_eq!(*window.workspace.borrow(), start, "{policy:?}");
        assert_eq!(*window.replayed.borrow(), start, "{policy:?}: the actions end where the edit does");
    }
}

/// The Move command during a resize by keys commits the resize, so Escape takes back the move alone. A resize that no key
/// changed ends without an edit.
#[trial]
fn a_move_that_begins_during_a_resize_by_keys_commits_the_resize() {
    use craft_ui::runtime::commands::{FireSource, WindowCommand, fire};

    for policy in [Some(EditPolicy::WriteThrough), Some(EditPolicy::OnCommit), None] {
        for resized in [true, false] {
            let name = format!("{policy:?}, resized: {resized}");
            let mut window = hosted_window(Column::new(vec![Group::new(vec![1, 2], 0)]), policy);
            let start = Arc::clone(&window.workspace.borrow());
            start_keys(&mut window, WindowCommand::Size);
            if resized {
                window.fixture.key(egui::Key::ArrowRight, Modifiers::NONE).idle(1);
            }
            assert!(fire(window.fixture.ctx(), WindowCommand::Move, FireSource::Menu), "{name}: the window moves by keys");
            window.fixture.idle(2);
            let sized = Arc::clone(&window.workspace.borrow());
            let events = std::mem::take(&mut *window.edits.borrow_mut());
            match (resized, events.as_slice()) {
                (true, [EditEvent::Begin { id, .. }, EditEvent::Update { .. }, EditEvent::Commit { id: ended, before, after, .. }, next]) => {
                    assert_eq!((ended, before), (id, &Mixed::Same(Arc::clone(&start))), "{name}");
                    assert!(after.layout().floating[0].rect.width() > start.layout().floating[0].rect.width(), "{name}: {events:?}");
                    assert_eq!(sized, *after, "{name}: the host holds the size");
                    assert!(matches!(next, EditEvent::Begin { id: next, .. } if next != id), "{name}: the move begins: {next:?}");
                }
                (false, [EditEvent::Begin { id, .. }, EditEvent::Cancel { id: ended, reason, before: None, .. }, next]) => {
                    assert_eq!((ended, *reason), (id, CancelReason::Unchanged), "{name}");
                    assert_eq!(sized, start, "{name}");
                    assert!(matches!(next, EditEvent::Begin { id: next, .. } if next != id), "{name}: the move begins: {next:?}");
                }
                _ => panic!("{name}: the resize ends before the move begins: {events:?}"),
            }

            window.fixture.key(egui::Key::ArrowRight, Modifiers::NONE).idle(1);
            assert_ne!(*window.replayed.borrow(), sized, "{name}: the arrow moves the window");
            window.fixture.key(egui::Key::Escape, Modifiers::NONE).idle(2);
            assert_eq!(*window.workspace.borrow(), sized, "{name}: Escape takes back the move alone");
            assert_eq!(*window.replayed.borrow(), sized, "{name}: and so do the actions");
        }
    }
}

/// A move that begins during a resize by keys starts from the window's first size when the binding's check refuses the
/// resize's commit.
#[trial]
fn a_move_after_a_refused_resize_by_keys_starts_from_the_first_size() {
    use craft_ui::runtime::commands::{FireSource, WindowCommand, fire};
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};

    const WIDTH: f32 = 200.0;
    let at = Rect::from_min_size(Pos2::new(300.0, 60.0), Vec2::new(WIDTH, 200.0));
    let start = Arc::new(Workspace::new(Layout::new(None, vec![Floating::single(100, vec![4], 0, at)])));
    let mut area = checked_area(&start, EditPolicy::OnCommit, |workspace| {
        if (workspace.layout().floating[0].rect.width() - WIDTH).abs() < 0.1 {
            Validity::Ok
        } else {
            Validity::Refuse(Message::new("The width stays"))
        }
    });
    let tabs = area.fixture.by_role(Role::TAB);
    let tab = *tabs.first().expect("the window shows its tab");
    area.fixture.frame(vec![access_request_on(AccessActionKind::Focus, &tab)]).idle(2);
    assert!(fire(area.fixture.ctx(), WindowCommand::Size, FireSource::Menu), "the window sizes by keys");
    area.fixture.idle(2).key(egui::Key::ArrowRight, Modifiers::NONE).idle(1);
    let rect = |workspace: &RefCell<SharedWorkspace>| workspace.borrow().layout().floating[0].rect;
    assert!(rect(&area.replayed).width() > WIDTH + 0.5, "the arrow proposes a larger width");

    assert!(fire(area.fixture.ctx(), WindowCommand::Move, FireSource::Menu), "the window moves by keys");
    area.fixture.idle(2);
    assert_eq!(*area.workspace.borrow(), start, "the check refuses the resize");
    assert_eq!(*area.replayed.borrow(), start, "and the actions take it back");
    area.fixture.key(egui::Key::ArrowRight, Modifiers::NONE).idle(1).key(egui::Key::Enter, Modifiers::NONE).idle(2);
    let moved = rect(&area.workspace);
    assert!(moved.left() > at.left() + 0.5, "the move is kept: {moved:?}");
    assert!((moved.width() - WIDTH).abs() < 0.1, "at the first width: {moved:?}");
    assert_eq!(*area.replayed.borrow(), *area.workspace.borrow(), "the actions end where the edits do");
}

/// A host's own edit between two arrows of a window's resize keeps the size the first one reached. When the host gives the
/// window itself another size, the next arrow starts from that one.
#[trial]
fn an_edit_of_the_host_between_two_arrows_keeps_the_size_unless_it_sizes_the_window() {
    use craft_ui::runtime::commands::WindowCommand;

    let wide =
        |workspace: &SharedWorkspace| workspace.layout().floating.iter().find(|window| window.contains(&1)).expect("the window stays").rect.width();
    let away = Rect::from_min_size(Pos2::new(500.0, 300.0), Vec2::splat(100.0));
    let larger = Rect::from_min_size(Pos2::new(200.0, 80.0), Vec2::new(180.0, 100.0));
    for policy in [EditPolicy::WriteThrough, EditPolicy::OnCommit] {
        for sizes_window in [false, true] {
            let name = format!("{policy:?}, the host sizes the window: {sizes_window}");
            let mut window = recorded_window(Column::new(vec![Group::new(vec![1, 2], 0)]), policy);
            let start = wide(&window.workspace.borrow());
            start_keys(&mut window, WindowCommand::Size);
            window.fixture.key(egui::Key::ArrowRight, Modifiers::NONE).idle(1);
            let step = wide(&window.replayed.borrow()) - start;
            assert!(step > 0.5, "{name}: the arrow widens the window");

            let edit = if sizes_window { Action::move_floating(1, larger) } else { Action::float(2, away) };
            for workspace in [&window.workspace, &window.replayed] {
                let mut workspace = workspace.borrow_mut();
                Arc::make_mut(&mut workspace).apply(edit.clone(), false, |_| Permissions::ALL).expect("the host's edit applies");
            }
            // The arrow comes in the first pass that shows the host's edit.
            window.fixture.key(egui::Key::ArrowRight, Modifiers::NONE).idle(1);
            window.fixture.key(egui::Key::Enter, Modifiers::NONE).idle(2);
            let expected = if sizes_window { larger.width() + step } else { start + 2.0 * step };
            let held = Arc::clone(&window.workspace.borrow());
            assert!((wide(&held) - expected).abs() < 0.1, "{name}: {} for {expected}", wide(&held));
            assert_eq!(held.layout().floating.len(), if sizes_window { 1 } else { 2 }, "{name}: the host's edit stays");
            assert_eq!(*window.replayed.borrow(), held, "{name}: the actions end where the edit does");
        }
    }
}

/// A host that renames a window's only panel between two arrows of its resize keeps the size the first one reached: the
/// next arrow adds to it, and Escape takes both back, the width of a collapsed column too.
#[trial]
fn a_window_whose_only_panel_is_renamed_keeps_its_running_resize() {
    use craft_ui::runtime::commands::WindowCommand;

    let plain = Column::new(vec![Group::new(vec![1], 0)]);
    let columns = [("plain", plain.clone()), ("collapsed", plain.with_iconic(true))];
    for (what, column) in columns {
        for policy in [Some(EditPolicy::WriteThrough), Some(EditPolicy::OnCommit), None] {
            for commits in [true, false] {
                let name = format!("{what}, {policy:?}, commits: {commits}");
                let mut window = hosted_window(column.clone(), policy);
                let first = right_side(&window);
                let mut renamed = Workspace::clone(&window.workspace.borrow());
                renamed.rename(&1, 3).expect("the panel takes another name");
                start_keys(&mut window, WindowCommand::Size);
                window.fixture.key(egui::Key::ArrowRight, Modifiers::NONE).idle(1);
                let step = right_side(&window) - first;
                assert!(step > 0.5, "{name}: the arrow widens the window");
                for workspace in [&window.workspace, &window.replayed] {
                    Arc::make_mut(&mut workspace.borrow_mut()).rename(&1, 3).expect("the panel takes another name");
                }
                window.fixture.idle(2);
                assert!((right_side(&window) - first - step).abs() < 0.1, "{name}: the window keeps its size under the new name");
                window.fixture.key(egui::Key::ArrowRight, Modifiers::NONE).idle(1);
                assert!((right_side(&window) - first - 2.0 * step).abs() < 0.1, "{name}: the next arrow adds to it");
                window.fixture.key(if commits { egui::Key::Enter } else { egui::Key::Escape }, Modifiers::NONE).idle(2);
                let side = if commits { first + 2.0 * step } else { first };
                assert!((right_side(&window) - side).abs() < 0.1, "{name}: {} for {side}", right_side(&window));
                let held = Arc::clone(&window.workspace.borrow());
                assert_eq!(*window.replayed.borrow(), held, "{name}: the actions end where the edits do");
                let last = window.edits.borrow().last().cloned();
                match last {
                    Some(EditEvent::Commit { before: Mixed::Same(before), after, .. }) if commits => {
                        assert_eq!(*before, renamed, "{name}: the commit goes back to the start under the new name");
                        assert_eq!(after, held, "{name}");
                    }
                    Some(EditEvent::Cancel { reason: CancelReason::Dismissed, .. }) if !commits => assert_eq!(*held, renamed, "{name}"),
                    last => panic!("{name}: the key ends the resize: {last:?}"),
                }
            }
        }
    }
}

/// The place that a host gives a window during its resize by keys stays when the Move command or a dock action ends that
/// resize before another arrow.
#[trial]
fn the_end_of_a_resize_by_keys_keeps_the_place_the_host_gave_the_window_since() {
    use craft_ui::docking::DockCommands;
    use craft_ui::runtime::commands::{FireSource, WindowCommand, fire};

    let placed = Rect::from_min_size(Pos2::new(240.0, 120.0), Vec2::new(180.0, 140.0));
    for policy in [EditPolicy::WriteThrough, EditPolicy::OnCommit] {
        for moves in [true, false] {
            let name = format!("{policy:?}, the Move command: {moves}");
            let mut window = recorded_window(Column::new(vec![Group::new(vec![1, 2], 0)]), policy);
            start_keys(&mut window, WindowCommand::Size);
            window.fixture.key(egui::Key::ArrowRight, Modifiers::NONE).idle(1);
            for workspace in [&window.workspace, &window.replayed] {
                let mut workspace = workspace.borrow_mut();
                let next = Arc::make_mut(&mut workspace);
                next.apply(Action::move_floating(1, placed), false, |_| Permissions::ALL).expect("the host places the window");
            }
            let ctx = window.fixture.ctx();
            let fired = if moves { fire(ctx, WindowCommand::Move, FireSource::Menu) } else { fire(ctx, DockCommands::ClosePanel, FireSource::Key) };
            assert!(fired, "{name}: the command runs");
            window.fixture.idle(2);
            let held = Arc::clone(&window.workspace.borrow());
            assert_eq!(held.layout().floating[0].rect, placed, "{name}");
            assert_eq!(held.layout().panels().len(), if moves { 2 } else { 1 }, "{name}");
            assert_eq!(*window.replayed.borrow(), held, "{name}: the actions end where the edits do");
            window.fixture.key(egui::Key::Escape, Modifiers::NONE).idle(2);
            assert_eq!(*window.workspace.borrow(), held, "{name}: Escape has nothing to take back");
            assert_eq!(*window.replayed.borrow(), held, "{name}");
        }
    }
}

/// A drop on the dock while a window is resized by keys follows the resize's commit, as every other dock action does: the
/// drop starts from the size the keys reached, and an undo history gets a step for each.
#[trial]
fn a_drop_on_the_dock_during_a_window_resize_by_keys_follows_its_commit() {
    use craft_ui::runtime::commands::{FireSource, WindowCommand, fire};
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};

    let at = Rect::from_min_size(Pos2::new(560.0, 60.0), Vec2::new(200.0, 200.0));
    let docked = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![1, 2], 0), Node::tabs(vec![3], 0));
    let start = Arc::new(Workspace::new(Layout::new(Some(docked), vec![Floating::single(100, vec![4], 0, at)])));
    let wide =
        |workspace: &SharedWorkspace| workspace.layout().floating.iter().find(|window| window.contains(&4)).expect("the window stays").rect.width();
    for policy in [Some(EditPolicy::WriteThrough), Some(EditPolicy::OnCommit), None] {
        let name = format!("{policy:?}");
        let mut area = hosted_area(&start, policy, |_| Validity::Ok);
        area.edits.borrow_mut().clear();
        let tabs = area.fixture.by_role(Role::TAB);
        let in_window = *tabs.iter().find(|tab| at.contains(tab.center())).expect("the window shows its tab");
        let mut left: Vec<_> = tabs.iter().filter(|tab| tab.center().x < 440.0).copied().collect();
        left.sort_by(|a, b| a.rect.left().total_cmp(&b.rect.left()));
        let [_, second] = left.as_slice() else { panic!("{name}: the left group shows its two tabs: {tabs:?}") };
        // The middle of the right group, below the window.
        let over = Pos2::new(675.0, 480.0);
        area.fixture.drag_hold_at(second.center(), over - second.center());

        area.fixture.frame(vec![access_request_on(AccessActionKind::Focus, &in_window)]).idle(2);
        assert!(fire(area.fixture.ctx(), WindowCommand::Size, FireSource::Menu), "{name}: the window sizes by keys");
        area.fixture.idle(2);
        for _ in 0..2 {
            area.fixture.key(egui::Key::ArrowRight, Modifiers::NONE).idle(1);
        }
        assert!(wide(&area.replayed.borrow()) > wide(&start), "{name}: the keys size the window during the drag");
        area.fixture.release_at(over).idle(2);

        let events = std::mem::take(&mut *area.edits.borrow_mut());
        let [gesture @ .., EditEvent::Set { before, after, .. }] = events.as_slice() else { panic!("{name}: the drop comes last: {events:?}") };
        let (began, reached) = only_gesture(gesture, &name);
        assert_eq!(began, start, "{name}: the commit goes back to the resize's start");
        assert!(wide(&reached) > wide(&start), "{name}: the commit holds the width");
        assert_eq!(*before, Mixed::Same(Arc::clone(&reached)), "{name}: the drop starts from what the resize reached");
        assert_ne!(after.layout().place(&2), start.layout().place(&2), "{name}: the tab moved");
        assert_eq!(*area.workspace.borrow(), *after, "{name}: the workspace holds both");
        assert_eq!(*area.replayed.borrow(), *after, "{name}: and so do the actions");

        // The mode of the keys still runs, and its end changes nothing more.
        area.fixture.key(egui::Key::Enter, Modifiers::NONE).idle(2);
        assert_eq!(area.edits.borrow().len(), 0, "{name}: {:?}", area.edits.borrow());
        assert_eq!(*area.workspace.borrow(), *after, "{name}");
    }
}

/// [`split_canvas_workspace`] with panels 1 and 2 in the lower row, whose group runs the dock commands.
fn commanded_split_workspace() -> SharedWorkspace {
    let Some(Node::Split { second: dock, .. }) = split_canvas_workspace().layout().root.clone() else { panic!("a dock beside the canvas") };
    let canvas = Node::split(Axis::Y, SplitSize::Ratio(0.5), Node::tabs(vec![13], 0), Node::tabs(vec![1, 2], 0));
    Arc::new(Workspace::new(Layout::new(Some(Node::split(Axis::X, SplitSize::Ratio(0.6), canvas, *dock)), Vec::new())))
}

/// The grip of the divider under panel 13 in an area over [`commanded_split_workspace`], and a drag of it.
fn commanded_split_drag(area: &RecordedArea) -> (Pos2, Vec2) {
    let above = area.view(13);
    let under = |rect: &Rect| (rect.center().y - above.bottom()).abs() < 12.0 && above.x_range().contains(rect.center().x);
    let divider = area.fixture.by_role(Role::SPLITTER).into_iter().find(|divider| under(&divider.rect)).expect("a divider under the upper row");
    (divider.center(), Vec2::new(0.0, 60.0))
}

/// A dock action during the drag of a split's divider follows the drag's commit, as for the divider of a column.
#[trial]
fn a_dock_action_during_a_split_drag_follows_its_commit() {
    use craft_ui::docking::DockCommands;
    use craft_ui::runtime::commands::{FireSource, fire};

    let start = commanded_split_workspace();
    let bound = |policy: EditPolicy| [(policy, false), (policy, true)];
    for (policy, moves) in [bound(EditPolicy::WriteThrough), bound(EditPolicy::OnCommit)].concat() {
        let name = format!("{policy:?}, the pointer moves: {moves}");
        let mut area = recorded_area(&start, policy);
        let (grip, by) = commanded_split_drag(&area);
        area.fixture.drag_hold_at(grip, by);
        assert!(fire(area.fixture.ctx(), DockCommands::ClosePanel, FireSource::Key), "{name}: a panel can close");
        let to = if moves { grip + by + Vec2::new(0.0, 10.0) } else { grip + by };
        area.fixture.frame(if moves { vec![pointer::moved(to)] } else { Vec::new() }).idle(2).release_at(to).settle();

        let events = std::mem::take(&mut *area.edits.borrow_mut());
        let [gesture @ .., EditEvent::Set { before, after, .. }] = events.as_slice() else { panic!("{name}: the action comes last: {events:?}") };
        let (began, reached) = only_gesture(gesture, &name);
        assert_eq!(began, start, "{name}: the commit goes back to the drag's start");
        assert_ne!(canvas_split(&reached), canvas_split(&start), "{name}: the commit holds the split's size");
        assert_eq!(*before, Mixed::Same(Arc::clone(&reached)), "{name}: the action starts from what the drag reached");
        assert_eq!(after.layout().panels().len(), start.layout().panels().len() - 1, "{name}: a panel closed");
        assert_eq!(*area.workspace.borrow(), *after, "{name}: the workspace holds both");
        assert_eq!(*area.replayed.borrow(), *after, "{name}: and so do the actions");
    }
}

/// The drag of a split's divider goes on as another gesture after an action that the binding's check refused: its release
/// commits the part since that action, Escape takes only that part back, and an end with no move since edits nothing.
#[trial]
fn a_split_drag_goes_on_as_another_gesture_after_a_refused_action() {
    use craft_ui::docking::DockCommands;
    use craft_ui::runtime::commands::{FireSource, fire};

    let start = commanded_split_workspace();
    assert_eq!(start.layout().panels().len(), 6, "the check below keeps every panel");
    let ends = ["release", "escape", "release in place", "escape in place"];
    let bound = |policy: EditPolicy| ends.map(|end| (policy, end));
    for (policy, end) in [bound(EditPolicy::WriteThrough), bound(EditPolicy::OnCommit)].concat() {
        let name = format!("{policy:?}, {end}");
        let mut area = checked_area(&start, policy, |workspace| {
            if workspace.layout().panels().len() == 6 { Validity::Ok } else { Validity::Refuse(Message::new("The panels stay")) }
        });
        let (grip, by) = commanded_split_drag(&area);
        area.fixture.drag_hold_at(grip, by);
        assert!(fire(area.fixture.ctx(), DockCommands::ClosePanel, FireSource::Key), "{name}: the command runs");
        area.fixture.idle(2);
        let (began, reached) = area.gesture(&name);
        assert_eq!(began, start, "{name}: the action ends the gesture");
        assert_ne!(canvas_split(&reached), canvas_split(&start), "{name}: at the size it reached");
        assert_eq!(*area.workspace.borrow(), reached, "{name}: the refused action leaves the commit");

        let to = if end.ends_with("in place") { grip + by } else { grip + by * 1.5 };
        if to != grip + by {
            area.fixture.frame(vec![pointer::moved(to)]).idle(1);
        }
        if end.starts_with("escape") {
            area.fixture.key(egui::Key::Escape, Modifiers::NONE);
        }
        area.fixture.release_at(to).settle();
        let events = std::mem::take(&mut *area.edits.borrow_mut());
        match (end, events.as_slice()) {
            ("release", [EditEvent::Begin { id, .. }, EditEvent::Update { .. }, EditEvent::Commit { id: ended, before, after, .. }]) => {
                assert_eq!((ended, before), (id, &Mixed::Same(Arc::clone(&reached))), "{name}");
                assert_ne!(canvas_split(after), canvas_split(&reached), "{name}: the later move counts");
                assert_eq!(*area.workspace.borrow(), *after, "{name}");
            }
            ("escape", [EditEvent::Begin { id, .. }, EditEvent::Update { .. }, EditEvent::Cancel { id: ended, before, .. }]) => {
                assert_eq!((ended, before), (id, &Some(Mixed::Same(Arc::clone(&reached)))), "{name}");
                assert_eq!(*area.workspace.borrow(), reached, "{name}");
            }
            ("release in place" | "escape in place", []) => assert_eq!(*area.workspace.borrow(), reached, "{name}"),
            _ => panic!("{name}: {events:?}"),
        }
        assert_eq!(*area.replayed.borrow(), *area.workspace.borrow(), "{name}: the actions end where the edits do");
    }
}

/// The canvas of [`Fitting`].
const CANVAS: u32 = 20;

/// Specs of [`fitting_area`]: the window of panel 2 takes the size of its content.
#[derive(PlainData)]
struct Fitting;

impl PanelSpecs<u32> for Fitting {
    fn spec(&self, panel: &u32) -> PanelSpec {
        let spec = PanelSpec::new(format!("Panel {panel}"));
        match *panel {
            2 => spec.float_fits_content(),
            CANVAS => spec.canvas(),
            _ => spec,
        }
    }
}

/// Panels of [`Fitting`], where panel 2 shows as many lines as the cell holds.
struct Lines(Rc<Cell<usize>>);

impl DockPanels<u32> for Lines {
    fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        for _ in 0..if *panel == 2 { self.0.get() } else { 1 } {
            Text::new("Line").show(ui);
        }
    }
}

/// A dock area with two rows, a window of panel 1 and a window that fits the content of panel 2, and what it reported.
struct FittingArea {
    fixture: Fixture,
    workspace: Rc<RefCell<SharedWorkspace>>,
    edits: Rc<RefCell<Vec<EditEvent<SharedWorkspace>>>>,
    /// The lines of panel 2.
    lines: Rc<Cell<usize>>,
    /// The right grip of panel 1's window and the rows' divider in the last pass.
    grips: Rc<Cell<[Option<Rect>; 2]>>,
}

/// A [`FittingArea`] with panel `above` over panel 14, bound with `policy`.
fn fitting_area(above: u32, policy: EditPolicy, config: DockConfig) -> FittingArea {
    let at = |x: f32| Rect::from_min_size(Pos2::new(x, 60.0), Vec2::new(120.0, 120.0));
    let floating = [(100, 1, 40.0), (101, 2, 400.0)].map(|(id, panel, x)| Floating::new(id, Column::new(vec![Group::new(vec![panel], 0)]), at(x)));
    let root = Node::split(Axis::Y, SplitSize::Ratio(0.6), Node::tabs(vec![above], 0), Node::tabs(vec![14], 0));
    let workspace: Rc<RefCell<SharedWorkspace>> = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), floating.to_vec())))));
    let edits: Rc<RefCell<Vec<EditEvent<SharedWorkspace>>>> = Rc::default();
    let grips: Rc<Cell<[Option<Rect>; 2]>> = Rc::default();
    let lines = Rc::new(Cell::new(1));
    let (held, recorded, shown_grips) = (Rc::clone(&workspace), Rc::clone(&edits), Rc::clone(&grips));
    let (specs, mut panels) = (Tracked::new(Fitting), Lines(Rc::clone(&lines)));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        let bind = Bind::bound(&mut workspace).policy(policy);
        let out = DockArea::new("Fitting windows", bind, &specs, &mut panels, config.clone()).show(ui);
        *held.borrow_mut() = workspace;
        recorded.borrow_mut().extend(out.edit);
        let grip = |is_grip: fn(&SourceKind<u32>) -> bool| out.sources.iter().find(|source| is_grip(&source.kind)).map(|source| source.rect);
        shown_grips.set([
            grip(|kind| matches!(kind, SourceKind::WindowResize(1, ResizeEdge::Right))),
            grip(|kind| matches!(kind, SourceKind::Divider(DividerKind::Split(_)))),
        ]);
    });
    fixture.room(Vec2::new(900.0, 700.0)).settle();
    edits.borrow_mut().clear();
    FittingArea { fixture, workspace, edits, lines, grips }
}

/// The height of the window that fits its content in a [`fitting_area`].
fn fitted_height(workspace: &SharedWorkspace) -> f32 {
    workspace.layout().floating.iter().find(|window| window.id == 101).expect("the window stays").rect.height()
}

/// A window whose content grows while another window is resized, or a split's divider dragged, takes its new size after
/// that gesture's commit, so an undo history keeps a step for each.
#[trial]
fn a_window_fit_waits_for_the_end_of_a_gesture() {
    let bound = |policy: EditPolicy| [(policy, "window"), (policy, "split")];
    for (policy, drags) in [bound(EditPolicy::WriteThrough), bound(EditPolicy::OnCommit)].concat() {
        let name = format!("{policy:?}, {drags}");
        let mut area = fitting_area(13, policy, DockConfig::default());
        let start = Arc::clone(&area.workspace.borrow());
        let [window, split] = area.grips.get();
        let (grip, by) = if drags == "window" { (window, Vec2::new(40.0, 0.0)) } else { (split, Vec2::new(0.0, 40.0)) };
        let grip = grip.expect("the grip shows").center();
        area.fixture.drag_hold_at(grip, by);
        area.lines.set(6);
        area.fixture.idle(3);
        let sets = |events: &[EditEvent<SharedWorkspace>]| events.iter().filter(|event| matches!(event, EditEvent::Set { .. })).count();
        assert_eq!(sets(&area.edits.borrow()), 0, "{name}: the fit waits: {:?}", area.edits.borrow());
        area.fixture.release_at(grip + by).settle();

        let events = area.edits.borrow();
        let [gesture @ .., EditEvent::Set { before, after, .. }] = events.as_slice() else { panic!("{name}: the fit comes last: {events:?}") };
        let (began, reached) = only_gesture(gesture, &name);
        assert_eq!(began, start, "{name}: the commit goes back to the gesture's start");
        assert_ne!(reached, start, "{name}: the gesture sized something");
        assert_eq!(*before, Mixed::Same(Arc::clone(&reached)), "{name}: the fit starts from what the gesture reached");
        assert!(fitted_height(after) > fitted_height(&reached), "{name}: the window grows with its content");
        assert_eq!(*area.workspace.borrow(), *after, "{name}: the workspace holds both");
    }
}

/// A window takes the size of its content again once the host closed the group whose divider was dragged over the canvas:
/// no divider is left to report the end of that drag.
#[trial]
fn a_window_fits_its_content_after_the_dragged_divider_left_the_canvas() {
    let mut area = fitting_area(CANVAS, EditPolicy::WriteThrough, DockConfig::default().docks_over_canvas(true));
    let grip = area.grips.get()[1].expect("the divider shows").center();
    let by = Vec2::new(0.0, 40.0);
    area.fixture.drag_hold_at(grip, by);
    assert!(matches!(area.edits.borrow().last(), Some(EditEvent::Update { .. })), "the drag runs: {:?}", area.edits.borrow());
    let close = Action::close(14);
    Arc::make_mut(&mut *area.workspace.borrow_mut()).apply(close, false, |_| Permissions::ALL).expect("the host closes the group");
    area.fixture.idle(2).release_at(grip + by).settle();
    assert_eq!(area.grips.get()[1], None, "no divider is left");
    let before = fitted_height(&area.workspace.borrow());
    area.lines.set(6);
    area.fixture.settle();
    assert!(fitted_height(&area.workspace.borrow()) > before, "the window grows with its content");
}

/// A host that closes a hidden panel during the drag of a split's divider changes the splits' paths, which the shown tree
/// does not tell. An action then ends the drag without a size for another split.
#[trial]
fn an_action_after_the_host_closed_a_hidden_panel_resizes_no_other_split() {
    use craft_ui::docking::{DockCommands, PanelKey};
    use craft_ui::runtime::commands::{FireSource, fire};

    for policy in [EditPolicy::WriteThrough, EditPolicy::OnCommit] {
        let half = |first, second| Node::split(Axis::Y, SplitSize::Ratio(0.5), first, second);
        let rows = half(Node::tabs(vec![13], 0), half(Node::tabs(vec![1, 2], 0), Node::tabs(vec![14], 0)));
        let root = Node::split(Axis::X, SplitSize::Ratio(0.3), Node::tabs(vec![3], 0), rows);
        let workspace: Rc<RefCell<SharedWorkspace>> = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
        let edits: Rc<RefCell<Vec<EditEvent<SharedWorkspace>>>> = Rc::default();
        let divider: Rc<Cell<Option<Rect>>> = Rc::default();
        let (held, recorded, shown) = (Rc::clone(&workspace), Rc::clone(&edits), Rc::clone(&divider));
        let mut panels = FloorViews { shown: ShownViews::default(), apart: false };
        let specs = Tracked::new(FloorSpecs);
        let keep = Tracked::new(std::collections::BTreeSet::from([13, 1, 2, 14].map(|panel: u32| PanelKey::of(&panel))));
        let mut fixture = Fixture::new(move |ui| {
            let mut workspace = held.borrow().clone();
            let bind = Bind::bound(&mut workspace).policy(policy);
            let area = DockArea::new("Hidden panel", bind, &specs, &mut panels, DockConfig::default());
            let out = area.hide(HidePanels::Except(&keep)).show(ui);
            *held.borrow_mut() = workspace;
            recorded.borrow_mut().extend(out.edit);
            let is_split = |kind: &SourceKind<u32>| matches!(kind, SourceKind::Divider(DividerKind::Split(_)));
            shown.set(out.sources.iter().find(|source| is_split(&source.kind)).map(|source| source.rect));
        });
        fixture.room(Vec2::new(900.0, 700.0)).settle();
        edits.borrow_mut().clear();
        let sizes = |workspace: &SharedWorkspace| {
            let root = workspace.layout().root.clone();
            let size = |path: &[bool]| match root.as_ref().and_then(|root| node_at(root, path)) {
                Some(Node::Split { size, .. }) => *size,
                other => panic!("the rows stay split: {other:?}"),
            };
            [size(&[]), size(&[true])]
        };

        let grip = divider.get().expect("the upper divider shows").center();
        fixture.drag_hold_at(grip, Vec2::new(0.0, 60.0));
        assert!(matches!(edits.borrow().last(), Some(EditEvent::Update { .. })), "{policy:?}: the drag runs: {:?}", edits.borrow());
        let close = Action::close(3);
        Arc::make_mut(&mut *workspace.borrow_mut()).apply(close, false, |_| Permissions::ALL).expect("the host closes the panel");
        let held = sizes(&workspace.borrow());
        assert!(fire(fixture.ctx(), DockCommands::ClosePanel, FireSource::Key), "{policy:?}: a panel can close");
        fixture.idle(2);
        assert_eq!(workspace.borrow().layout().panels().len(), 3, "{policy:?}: a panel closed");
        assert_eq!(sizes(&workspace.borrow()), held, "{policy:?}: each split keeps the size the host held");
    }
}

/// A size of a split that the binding's check refused as an action ended the drag is not proposed again by a release where
/// the pointer did not move since, though the check would take it by then.
#[trial]
fn a_refused_split_size_is_not_proposed_again_at_the_release() {
    use craft_ui::docking::DockCommands;
    use craft_ui::runtime::commands::{FireSource, fire};

    thread_local! {
        /// Whether the check takes a change.
        static TAKES: Cell<bool> = const { Cell::new(false) };
    }
    let start = commanded_split_workspace();
    let check: WorkspaceCheck = |_| if TAKES.get() { Validity::Ok } else { Validity::Refuse(Message::new("The workspace stays")) };
    let mut area = checked_area(&start, EditPolicy::OnCommit, check);
    let (grip, by) = commanded_split_drag(&area);
    area.fixture.drag_hold_at(grip, by);
    assert!(fire(area.fixture.ctx(), DockCommands::ClosePanel, FireSource::Key), "the command runs");
    area.fixture.idle(2);
    let last = area.edits.borrow().last().cloned();
    assert!(matches!(last, Some(EditEvent::Cancel { reason: CancelReason::Refused, .. })), "the check refuses the drag's size: {last:?}");
    area.edits.borrow_mut().clear();
    TAKES.set(true);
    area.fixture.release_at(grip + by).settle();
    assert_eq!(area.edits.borrow().len(), 0, "{:?}", area.edits.borrow());
    assert_eq!(*area.workspace.borrow(), start, "the workspace stays");
}

/// The release of a resize that a dock action ended edits nothing where the pointer did not move since.
#[trial]
fn the_release_after_a_dock_action_ended_a_window_resize_edits_nothing() {
    use craft_ui::docking::DockCommands;
    use craft_ui::runtime::commands::{FireSource, fire};

    // The second command expands the window, whose drag goes on from the width of the collapsed one.
    let commands = [DockCommands::ClosePanel, DockCommands::CollapseToIcons];
    let bound = |policy: EditPolicy| commands.map(|command| (policy, command));
    for (policy, command) in [bound(EditPolicy::WriteThrough), bound(EditPolicy::OnCommit)].concat() {
        let name = format!("{policy:?}, {command:?}");
        let collapsed = Column::new(vec![Group::new(vec![1, 2], 0)]).with_iconic(true);
        let mut window = recorded_window(collapsed, policy);
        let grip = window.grip.get().expect("the window shows its right grip").center();
        let by = Vec2::new(40.0, 0.0);
        window.fixture.drag_hold_at(grip, by);
        assert!(fire(window.fixture.ctx(), command, FireSource::Key), "{name}: the command runs");
        window.fixture.idle(2);
        let changed = Arc::clone(&window.workspace.borrow());
        let floating = &changed.layout().floating[0];
        let expected = if command == DockCommands::ClosePanel { (1, true) } else { (2, false) };
        assert_eq!((floating.panels().count(), floating.column.iconic), expected, "{name}: the action took effect");
        window.edits.borrow_mut().clear();
        window.fixture.release_at(grip + by).settle();
        assert_eq!(window.edits.borrow().len(), 0, "{name}: {:?}", window.edits.borrow());
        assert_eq!(*window.workspace.borrow(), changed, "{name}");
    }
}

/// A resize by keys that a dock action ends before the first key changed nothing, and leaves no edit of its own.
#[trial]
fn a_dock_action_ends_an_untouched_window_resize_without_an_edit() {
    use craft_ui::docking::DockCommands;
    use craft_ui::runtime::commands::{FireSource, WindowCommand, fire};

    for policy in [EditPolicy::WriteThrough, EditPolicy::OnCommit] {
        let collapsed = Column::new(vec![Group::new(vec![1, 2], 0)]).with_iconic(true);
        let mut window = recorded_window(collapsed, policy);
        let start = Arc::clone(&window.workspace.borrow());
        window.fixture.key(egui::Key::Tab, Modifiers::NONE).idle(2);
        assert!(fire(window.fixture.ctx(), WindowCommand::Size, FireSource::Menu), "{policy:?}: the window sizes by keys");
        window.fixture.idle(2);
        assert!(fire(window.fixture.ctx(), DockCommands::ClosePanel, FireSource::Key), "{policy:?}: a panel can close");
        window.fixture.idle(2);
        let events = std::mem::take(&mut *window.edits.borrow_mut());
        let [EditEvent::Begin { id, .. }, EditEvent::Cancel { id: ended, reason, before: None, .. }, EditEvent::Set { before, after, .. }] =
            events.as_slice()
        else {
            panic!("{policy:?}: the resize ends without an edit, then the panel closes: {events:?}")
        };
        assert_eq!((ended, *reason), (id, CancelReason::Unchanged), "{policy:?}");
        assert_eq!(*before, Mixed::Same(start), "{policy:?}: the action starts from the workspace as it was");
        assert_eq!(*window.workspace.borrow(), *after, "{policy:?}");
        assert_eq!(*window.replayed.borrow(), *after, "{policy:?}");
    }
}

/// A drag of a divider in a dock column or an accordion is one gesture of the area's edit, also for a host that takes
/// the commit alone: the commit holds the sizes the release saves, and its `before` is the workspace the drag began
/// with, whose sizes the user had not set.
#[trial]
fn a_column_divider_drag_is_one_gesture() {
    let start = floor_workspace([None, Some(500.0), None]);
    let sections = Arc::new(Workspace::new(Layout::new(Some(Node::stack(vec![StackEntry::new(10), StackEntry::new(12)])), Vec::new())));
    for policy in [EditPolicy::WriteThrough, EditPolicy::OnCommit] {
        for divider in ["groups", "column edge", "sections"] {
            let name = format!("{divider}, {policy:?}");
            let start = if divider == "sections" { &sections } else { &start };
            let mut area = recorded_area(start, policy);
            let (grip, by) = match divider {
                "groups" => (last_grip(&area.shown), Vec2::new(0.0, -250.0)),
                "column edge" => (area.edge.get().expect("the column shows its edge").center(), Vec2::new(-40.0, 0.0)),
                _ => {
                    let dividers = area.fixture.by_role(Role::SPLITTER);
                    (dividers.first().expect("the accordion shows its divider").rect.center(), Vec2::new(0.0, 40.0))
                }
            };
            area.fixture.drag_hold_at(grip, by).release_at(grip + by).settle();
            let (before, after) = area.gesture(&name);
            assert_eq!(before, *start, "{name}: the commit goes back to the drag's start");
            assert_ne!(after, before, "{name}: the drag changes the workspace");
            assert_eq!(after, *area.workspace.borrow(), "{name}: the commit holds what the release saved");
            if divider == "groups" {
                let heights: Vec<_> = end_columns(after.layout())[0].groups.iter().map(|group| group.height).collect();
                assert!(heights[1].is_some_and(|height| height < 400.0), "{name}: the group above the divider shrinks: {heights:?}");
                assert!(heights[0].is_some(), "{name}: the commit holds the height the release saves: {heights:?}");
            }
        }
    }
}

/// A key moves a divider in one edit, with the heights the area saves with it.
#[trial]
fn a_key_on_a_column_divider_is_one_edit() {
    let start = floor_workspace([None, Some(500.0), None]);
    let mut area = recorded_area(&start, EditPolicy::WriteThrough);
    focus_last_divider(&mut area.fixture, &area.shown);
    area.fixture.key(egui::Key::Home, Modifiers::NONE).settle();
    let events = area.edits.borrow();
    let [EditEvent::Set { before, after, .. }] = events.as_slice() else { panic!("one edit: {events:?}") };
    assert_eq!(*before, Mixed::Same(Arc::clone(&start)));
    assert_eq!(*after, *area.workspace.borrow());
    assert!(end_columns(after.layout())[0].groups[0].height.is_some(), "the height the move saves is in the edit");
}

/// A drag whose commit the binding's check refuses ends with the sizes it began with.
#[trial]
fn a_refused_column_divider_drag_goes_back() {
    let start = floor_workspace([None, Some(500.0), None]);
    let check = |workspace: &SharedWorkspace| {
        let kept = end_columns(workspace.layout())[0].groups[1].height == Some(500.0);
        if kept { Validity::Ok } else { Validity::Refuse(Message::new("The group keeps its height")) }
    };
    let mut area = checked_area(&start, EditPolicy::WriteThrough, check);
    let (grip, up) = (last_grip(&area.shown), Vec2::new(0.0, -100.0));
    area.fixture.drag_hold_at(grip, up);
    assert_ne!(*area.workspace.borrow(), start, "the drag shows as it moves");
    area.fixture.release_at(grip + up).settle();
    let events = area.edits.borrow();
    let last = events.last().expect("the drag was reported");
    assert!(matches!(last, EditEvent::Cancel { reason: CancelReason::Refused, before: Some(_), .. }), "{events:?}");
    assert_eq!(*area.workspace.borrow(), start);
}

/// A divider key reports no edit when the binding's check refuses the move or restores the starting size.
#[trial]
fn a_column_divider_key_reports_no_edit_when_the_check_keeps_the_height() {
    let start = floor_workspace([None, Some(500.0), None]);
    let checks: [(&str, WorkspaceCheck); 2] = [
        ("refused", |workspace| {
            let kept = end_columns(workspace.layout())[0].groups[1].height == Some(500.0);
            if kept { Validity::Ok } else { Validity::Refuse(Message::new("The group keeps its height")) }
        }),
        ("fixed to the starting height", |_| Validity::Fix(floor_workspace([None, Some(500.0), None]))),
    ];
    for (name, check) in checks {
        let mut area = checked_area(&start, EditPolicy::WriteThrough, check);
        focus_last_divider(&mut area.fixture, &area.shown);
        area.fixture.key(egui::Key::Home, Modifiers::NONE).settle();
        assert_eq!(*area.workspace.borrow(), start, "{name}: the workspace keeps its starting value");
        assert!(area.edits.borrow().is_empty(), "{name}: no edit was reported: {:?}", area.edits.borrow());
    }
}

/// The width the user gave the dock column of [`floor_workspace`].
fn dock_width(workspace: &SharedWorkspace) -> Option<f32> {
    end_columns(workspace.layout())[0].width
}

fn with_dock_width(workspace: &SharedWorkspace, width: f32) -> SharedWorkspace {
    let mut sized = Arc::clone(workspace);
    Arc::make_mut(&mut sized).apply(Action::resize_column(11, width), false, |_| Permissions::ALL).expect("the column takes the width");
    sized
}

/// The check that keeps the dock column at most `most` wide.
fn at_most(workspace: &SharedWorkspace, most: f32) -> Validity<SharedWorkspace> {
    if dock_width(workspace).is_some_and(|width| width > most) { Validity::Fix(with_dock_width(workspace, most)) } else { Validity::Ok }
}

/// A binding's check may give a divider drag another size than the pointer proposed. The drag goes on at that size and
/// ends with one commit of it, or without one when the check never lets the size leave the drag's start.
#[trial]
fn a_check_that_holds_a_column_edge_keeps_its_drag() {
    let start = with_dock_width(&floor_workspace([None, Some(500.0), None]), 280.0);
    let by = Vec2::new(-80.0, 0.0);
    for policy in [EditPolicy::WriteThrough, EditPolicy::OnCommit] {
        let mut area = checked_area(&start, policy, |workspace| at_most(workspace, 320.0));
        let grip = area.edge.get().expect("the column shows its edge").center();
        area.fixture.drag_hold_at(grip, by).release_at(grip + by).settle();
        let (before, after) = area.gesture("a check that stops the edge on its way");
        assert_eq!(before, start, "{policy:?}");
        assert_eq!(dock_width(&after), Some(320.0), "{policy:?}");
        assert_eq!(after, *area.workspace.borrow(), "{policy:?}");

        let mut area = checked_area(&start, policy, |workspace| at_most(workspace, 280.0));
        let grip = area.edge.get().expect("the column shows its edge").center();
        area.fixture.drag_hold_at(grip, by).release_at(grip + by).settle();
        let events = area.edits.borrow();
        let last = events.last().expect("the drag was reported");
        assert!(matches!(last, EditEvent::Cancel { reason: CancelReason::Unchanged, .. }), "{policy:?}: nothing to undo: {events:?}");
        assert_eq!(*area.workspace.borrow(), start, "{policy:?}");
    }
}

/// The binding's check runs once on the commit of a divider drag: the binding holds the value the commit reports, also
/// where the check would change its own answer again. The commit goes back to the drag's start, without what the check
/// changed beside the width.
#[trial]
fn a_column_divider_commit_is_checked_once() {
    let start = with_dock_width(&floor_workspace([None, Some(500.0), None]), 280.0);
    let by = Vec2::new(-40.0, 0.0);
    for policy in [EditPolicy::WriteThrough, EditPolicy::OnCommit] {
        let mut area = checked_area(&start, policy, |workspace| match dock_width(workspace) {
            Some(width) => {
                let mut fixed = with_dock_width(workspace, width + 5.0);
                let height = Action::resize_group(10, Some(120.0));
                Arc::make_mut(&mut fixed).apply(height, false, |_| Permissions::ALL).expect("the group takes the height");
                Validity::Fix(fixed)
            }
            None => Validity::Ok,
        });
        let grip = area.edge.get().expect("the column shows its edge").center();
        area.fixture.drag_hold_at(grip, by).release_at(grip + by).settle();
        let (before, after) = area.gesture("a check that adds to the width");
        assert_eq!(before, start, "{policy:?}: an undo takes back what the check changed too");
        assert_eq!(dock_width(&after), dock_width(&area.workspace.borrow()), "{policy:?}: the binding holds the commit");
    }
}

/// A host that takes back what a divider drag did, as an undo to an earlier step of the drag does, ends the drag. The
/// divider sets nothing more until the button is up, and the next drag is a gesture of its own.
#[trial]
fn a_column_divider_drag_the_host_takes_back_stays_ended() {
    let start = floor_workspace([None, Some(500.0), None]);
    let up = Vec2::new(0.0, -100.0);
    for (host, policy) in [("bound with WriteThrough", Some(EditPolicy::WriteThrough)), ("given", None)] {
        for (restore, previous_pass) in [("restore the start of the last pass", true), ("restore the drag's start", false)] {
            let name = format!("{host}, {restore}");
            let mut area = hosted_area(&start, policy, |_| Validity::Ok);
            let grip = last_grip(&area.shown);
            area.fixture.drag_hold_at(grip, up);
            let earlier = Arc::clone(&area.workspace.borrow());
            area.fixture.frame(vec![pointer::moved(grip + up * 1.5)]);
            assert_ne!(*area.workspace.borrow(), earlier, "{name}: the drag goes on");
            let restored = if previous_pass { earlier } else { Arc::clone(&start) };
            *area.workspace.borrow_mut() = Arc::clone(&restored);
            area.fixture.frame(vec![pointer::moved(grip + up * 0.5)]).idle(2);
            assert_eq!(*area.workspace.borrow(), restored, "{name}: the held divider leaves the host's sizes");
            area.fixture.release_at(grip + up * 0.5).settle();
            assert_eq!(*area.workspace.borrow(), restored, "{name}: the release saves nothing");
            {
                let events = area.edits.borrow();
                let last = events.last().unwrap_or_else(|| panic!("{name}: expected a drag event"));
                let ended = matches!(last, EditEvent::Cancel { reason: CancelReason::HostChanged, before: None, .. });
                assert!(ended, "{name}: no gesture follows the end of the drag: {events:?}");
            }

            area.edits.borrow_mut().clear();
            let grip = last_grip(&area.shown);
            area.fixture.drag_hold_at(grip, up).release_at(grip + up).settle();
            area.gesture(&format!("{name}: the next drag"));
        }
    }
}

/// The commit of a divider drag keeps what the host changed meanwhile on both sides, so an undo takes back the drag
/// alone. A drag in an arrangement that another one replaced, or whose group or whole column the host moved or whose group
/// it gave another height, ends without an undo of the host's change.
#[trial]
fn a_column_divider_drag_keeps_the_hosts_edits() {
    let start = floor_workspace([None, Some(500.0), None]);
    let up = Vec2::new(0.0, -100.0);
    for policy in [EditPolicy::WriteThrough, EditPolicy::OnCommit] {
        let mut area = recorded_area(&start, policy);
        let grip = last_grip(&area.shown);
        area.fixture.drag_hold_at(grip, up);
        let minimize = Action::set_minimized(10, true);
        Arc::make_mut(&mut *area.workspace.borrow_mut()).apply(minimize.clone(), false, |_| Permissions::ALL).expect("the group minimizes");
        area.fixture.release_at(grip + up).settle();
        let (before, after) = area.gesture("a minimized group");
        let mut minimized = Workspace::clone(&start);
        minimized.apply(minimize, false, |_| Permissions::ALL).expect("the group minimizes");
        assert_eq!(*before, minimized, "{policy:?}: the drag's sizes go back and the group stays minimized");
        let groups = &end_columns(after.layout())[0].groups;
        assert!(groups[0].minimized, "{policy:?}: the commit keeps the group minimized");
        assert!(groups[1].height.is_some_and(|height| height < 450.0), "{policy:?}: the commit keeps the drag: {groups:?}");
    }

    let host_changed =
        |event: &EditEvent<SharedWorkspace>| matches!(event, EditEvent::Cancel { reason: CancelReason::HostChanged, before: None, .. });
    let away = Action::move_panel(11, Target::at(10, DockPlacement::tab(None)));
    for change in [away, Action::resize_group(11, Some(450.0)), Action::resize_group(11, Some(500.0))] {
        let mut area = recorded_area(&start, EditPolicy::WriteThrough);
        let grip = last_grip(&area.shown);
        area.fixture.drag_hold_at(grip, up);
        let applied = Arc::make_mut(&mut *area.workspace.borrow_mut()).apply(change.clone(), false, |_| Permissions::ALL);
        assert!(applied.is_ok(), "{change:?}: {applied:?}");
        area.fixture.release_at(grip + up).settle();
        let events = area.edits.borrow();
        assert!(events.iter().any(host_changed), "{change:?}: the drag ends: {events:?}");
    }

    // The whole column moves, so its groups still hold the panels they held.
    for policy in [EditPolicy::WriteThrough, EditPolicy::OnCommit] {
        let mut area = recorded_area(&start, policy);
        let grip = last_grip(&area.shown);
        area.fixture.drag_hold_at(grip, up);
        let to_start = Action::move_column(11, Target::new_dock(DockEdge::Start));
        for workspace in [&area.workspace, &area.replayed] {
            let applied = Arc::make_mut(&mut *workspace.borrow_mut()).apply(to_start.clone(), false, |_| Permissions::ALL);
            assert!(applied.is_ok(), "the column moves: {applied:?}");
        }
        let moved = Arc::clone(&area.workspace.borrow());
        area.fixture.release_at(grip + up).settle();
        let events = area.edits.borrow();
        assert!(events.last().is_some_and(host_changed), "{policy:?}: the drag ends with the move: {events:?}");
        assert_eq!(*area.workspace.borrow(), moved, "{policy:?}: the moved column keeps the host's sizes");
        assert_eq!(*area.replayed.borrow(), moved, "{policy:?}: and so it does where the host replays the actions");
    }

    let mut area = recorded_area(&start, EditPolicy::WriteThrough);
    let grip = last_grip(&area.shown);
    area.fixture.drag_hold_at(grip, up);
    let other = floor_workspace([None, Some(250.0), None]);
    Arc::make_mut(&mut *area.workspace.borrow_mut()).replace(Arc::unwrap_or_clone(Arc::clone(&other)));
    area.fixture.release_at(grip + up).settle();
    let events = area.edits.borrow();
    let last = events.last().expect("the drag was reported");
    assert!(host_changed(last), "the drag ends: {events:?}");
    assert_eq!(*area.workspace.borrow(), other, "the new arrangement is as the host gave it");
}

/// A dock command that runs during a divider drag is an edit of its own: the drag commits what it did before it, so an
/// undo history that closes the open gesture on a `Set` keeps both.
#[trial]
fn a_dock_command_during_a_column_divider_drag_follows_its_commit() {
    use craft_ui::docking::DockCommands;
    use craft_ui::runtime::commands::{FireSource, fire};

    let start = floor_workspace([None, Some(500.0), None]);
    let mut area = recorded_area(&start, EditPolicy::WriteThrough);
    let grip = last_grip(&area.shown);
    let by = Vec2::new(0.0, -100.0);
    area.fixture.drag_hold_at(grip, by);
    assert!(area.edits.borrow().iter().any(|event| matches!(event, EditEvent::Begin { .. })), "the drag began");

    assert!(fire(area.fixture.ctx(), DockCommands::ClosePanel, FireSource::Key), "a panel can close");
    area.fixture.idle(2);
    let panels = |workspace: &SharedWorkspace| workspace.layout().panels().len();
    assert_eq!(panels(&area.workspace.borrow()), 3, "a panel closed while the divider was held");
    area.fixture.release_at(grip + by).settle();

    let events = area.edits.borrow();
    let mut open = None;
    let mut closed_panel = false;
    for event in events.iter() {
        match event {
            EditEvent::Begin { id, .. } => {
                assert!(open.replace(*id).is_none(), "another gesture began before the open gesture ended: {events:?}");
            }
            EditEvent::Commit { id, .. } | EditEvent::Cancel { id, .. } => assert_eq!(open.take(), Some(*id), "{events:?}"),
            EditEvent::Set { before, after, .. } => {
                assert!(open.is_none(), "a Set arrived before the open gesture ended: {events:?}");
                closed_panel |= matches!(before, Mixed::Same(before) if panels(before) > panels(after));
            }
            _ => {}
        }
    }
    assert!(open.is_none(), "every gesture ended: {events:?}");
    assert!(closed_panel, "the dock command recorded a Set: {events:?}");
}

/// The scrolling sizing path reaches host views too, including those drawn apart from the dock tree.
#[trial]
fn scrolling_host_views_keep_saved_heights_and_viewport_clips() {
    for apart in [false, true] {
        for saved_at in [0, 1] {
            let mut groups: Vec<_> = (10..13).map(|panel| Group::new(vec![panel], 0)).collect();
            groups[saved_at].height = Some(400.0);
            let column = Column::new(groups);
            let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![1], 0), Node::dock(DockEdge::End, vec![column]));
            let workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
            let shown = Rc::new(RefCell::new(Vec::new()));
            let mut panels = FloorViews { shown: Rc::clone(&shown), apart };
            let specs = Tracked::new(FloorSpecs);
            let mut fixture = Fixture::new(move |ui| {
                panels.shown.borrow_mut().clear();
                DockArea::new("Saved heights", Bind::given(Arc::clone(&workspace)), &specs, &mut panels, DockConfig::default()).show(ui);
            });
            for height in [300.0, 1000.0, 300.0] {
                fixture.room(Vec2::new(900.0, height)).settle();
                let views = shown.borrow();
                let (_, saved, _) = views.iter().find(|(panel, _, _)| *panel == 10 + saved_at as u32).expect("the saved group's view runs");
                if height < 400.0 {
                    assert!(saved.height() >= 400.0, "apart {apart}, saved {saved_at}, room {height}: {saved:?}");
                }
                assert!(
                    views.iter().all(|(_, _, clip)| clip.top() >= 0.0 && clip.bottom() <= height),
                    "host views keep the viewport clip: {views:?}"
                );
                if height > 400.0 {
                    assert!(views.iter().all(|(_, rect, clip)| clip.contains_rect(*rect)), "fitting views keep their whole rect: {views:?}");
                }
            }
        }
    }
}
