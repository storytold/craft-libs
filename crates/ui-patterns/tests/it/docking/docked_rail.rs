//! A docked tool rail too short for its tools: its scroll bar at rest and the dock column's edge each take the pointer.

use craft_behavior::Axis;
use craft_behavior::dock::{Column, DockEdge, Group, Layout, Node, SplitSize, Workspace};
use craft_theme::{AppSizes, SizeValue};
use craft_ui::contract::{Bind, BodyCx, Role, Tracked};
use craft_ui::docking::{DockConfig, DockGrid, DockPanels, DockSizes, GroupAt, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::rails::{LastUsed, RailTool, ToolRail, ToolSlot};
use craft_ui::runtime::commands::EditCommands;
use craft_ui::runtime::env::{Direction, RootEnv, with_env};
use craft_ui::style::StyleCx;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const RAIL: usize = 1;
const CANVAS: usize = 2;

/// More tools than one column of the room shows.
const TOOLS: u8 = 20;

const ROOM: Vec2 = Vec2::new(600.0, 300.0);

#[derive(craft_ui::contract::PlainData)]
struct Specs;

impl PanelSpecs<usize> for Specs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        if *panel == RAIL { PanelSpec::new("Toolbar").grid(DockGrid::rail(usize::from(TOOLS))) } else { PanelSpec::new("Canvas") }
    }
}

struct Panels {
    slots: Tracked<Vec<ToolSlot<u8>>>,
    last: Tracked<LastUsed<u8>>,
}

impl DockPanels<usize> for Panels {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn group_view(&mut self, panels: &[usize], _: usize, ui: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        if !panels.contains(&RAIL) {
            return None;
        }
        let rail = ToolRail::new("Toolbar", &self.slots, &0u8, &self.last).bar_at_rest();
        match at {
            GroupAt::Measure(width) => Some(rail.measure_rail(ui, width, |_, _| {}).y),
            GroupAt::Show(rect) => {
                rail.show_rail(ui, |_, _| {});
                Some(rect.height())
            }
        }
    }
}

/// Returns a dock with a one-column rail on its start edge and the dock's workspace.
fn docked(direction: Direction, hit_target: Option<f32>) -> (Fixture, Rc<RefCell<Arc<Workspace<usize>>>>) {
    let dock = Node::dock(DockEdge::Start, vec![Column::new(vec![Group::new(vec![RAIL], 0)]).with_steps(1)]);
    let root = Node::split(Axis::X, SplitSize::FixedFirst(120.0), dock, Node::tabs(vec![CANVAS], 0));
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let (held, specs) = (Rc::clone(&workspace), Tracked::new(Specs));
    let slots = (0..TOOLS).map(|id| ToolSlot::new(u32::from(id), vec![RailTool::new(id, EditCommands::Undo)])).collect();
    let mut panels = Panels { slots: Tracked::new(slots), last: Tracked::new(LastUsed::default()) };
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |o| o.direction = Some(direction),
            |ui| {
                let mut shown = held.borrow().clone();
                let _ = DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut panels, DockConfig::default()).show(ui);
                *held.borrow_mut() = shown;
            },
        );
    });
    let mut root = RootEnv::default();
    if let Some(hit_target) = hit_target {
        let mut sizes = AppSizes::default();
        sizes.all.insert("size.hit.target".to_owned(), SizeValue::Number(hit_target));
        root.sizes = Arc::new(sizes);
    }
    fixture.root(root).room(ROOM).settle();
    (fixture, workspace)
}

/// The rail's rect and the rect of its first tool's button.
fn rail_and_first(fixture: &Fixture) -> (Rect, Rect) {
    let rail = fixture.by_role(Role::TOOLBAR).first().expect("the rail shows").rect;
    let tools = fixture.by_role(Role::BUTTON).into_iter().map(|button| button.rect);
    let first = tools
        .filter(|tool| tool.width() > 1.0 && rail.x_range().contains(tool.center().x) && tool.bottom() > rail.top())
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .expect("the rail shows its tools");
    (rail, first)
}

/// Finds the scroll thumb at rest by its narrow shape and its outer edge in the padding beside the tools.
fn thumb(fixture: &mut Fixture, rail: Rect, tool: Rect, direction: Direction) -> Rect {
    fixture.frame(vec![moved(Pos2::new(ROOM.x - 20.0, ROOM.y - 20.0))]).settle();
    let band = match direction {
        Direction::Rtl => rail.left()..=tool.left(),
        _ => tool.right()..=rail.right(),
    };
    let band = Rect::from_x_y_ranges(band, rail.y_range()).expand(0.5);
    let shapes = fixture.frame_shapes();
    let bars = shapes.iter().map(egui::Shape::visual_bounding_rect);
    bars.filter(|bar| {
        let outer = if direction == Direction::Rtl { bar.left() } else { bar.right() };
        bar.is_positive()
            && band.contains(Pos2::new(outer, bar.top()))
            && band.contains(Pos2::new(outer, bar.bottom()))
            && bar.height() > 4.0 * bar.width()
            && bar.height() < rail.height() - 1.0
    })
    .min_by(|a, b| a.width().total_cmp(&b.width()))
    .expect("a rail too short for its tools shows its scroll bar at rest")
}

/// Drags from `from` by `by` in four moves.
fn drag(fixture: &mut Fixture, from: Pos2, by: Vec2) {
    fixture.frame(vec![moved(from)]).frame(vec![press(from)]);
    for step in 1..=4_u8 {
        fixture.frame(vec![moved(from + by * (f32::from(step) / 4.0))]);
    }
    fixture.frame(vec![release(from + by)]).settle();
}

fn steps(workspace: &Workspace<usize>) -> Option<u16> {
    match &workspace.layout().root {
        Some(Node::Split { first, .. }) => match first.as_ref() {
            Node::Dock { columns, .. } => columns[0].steps,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

/// A drag on the thumb that a docked rail shows at rest scrolls its tools, whichever column of the thumb's pixels is
/// pressed, and leaves the column's width alone.
#[trial]
fn dragging_a_docked_rails_bar_scrolls_it() {
    for hit_target in [None, Some(16.0)] {
        for direction in [Direction::Ltr, Direction::Rtl] {
            for inset in [0.25, 0.5, 0.75] {
                let (mut fixture, workspace) = docked(direction, hit_target);
                let (rail, first) = rail_and_first(&fixture);
                let bar = thumb(&mut fixture, rail, first, direction);
                drag(&mut fixture, Pos2::new(bar.left() + bar.width() * inset, bar.center().y), Vec2::new(0.0, 100.0));
                let scrolled = thumb(&mut fixture, rail, first, direction);
                let moved_by = scrolled.top() - bar.top();
                assert!(moved_by > 50.0, "{hit_target:?}, {direction:?}: the bar follows the pointer: {bar:?} to {scrolled:?} in {rail:?}");
                assert_eq!(steps(&workspace.borrow()), Some(1), "{hit_target:?}, {direction:?}: the column keeps its one step");
            }
        }
    }
}

/// The inner edge takes the last move of a drag that comes in the frame of its release.
#[trial]
fn the_edge_of_a_docked_rail_takes_the_move_that_comes_with_the_release() {
    for (direction, sign) in [(Direction::Ltr, 1.0), (Direction::Rtl, -1.0)] {
        let (mut fixture, workspace) = docked(direction, None);
        let step = DockSizes::of(fixture.ctx()).rail_step;
        let (rail, _) = rail_and_first(&fixture);
        let edge = if direction == Direction::Rtl { rail.left() } else { rail.right() };
        let from = Pos2::new(edge - sign, rail.center().y);
        let to = from + Vec2::new(sign * (step + 10.0), 0.0);
        fixture.drag_hold_at(from, Vec2::new(sign * 8.0, 0.0));
        assert_eq!(steps(&workspace.borrow()), Some(1), "{direction:?}: the drag is short of a step");
        fixture.frame(vec![moved(to), release(to), moved(from)]).settle();
        assert_eq!(steps(&workspace.borrow()), Some(2), "{direction:?}: the release widens the column by a step");
    }
}

/// A drag on the inner edge of a docked rail's column, anywhere in the reach of the edge, still widens the column while
/// the rail shows its scroll bar.
#[trial]
fn the_edge_of_a_docked_rail_that_scrolls_still_resizes_it() {
    for fraction in [0.25, 0.6, 0.75, 0.9] {
        let (mut fixture, workspace) = docked(Direction::Ltr, None);
        let sizes = DockSizes::of(fixture.ctx());
        let padding = StyleCx::with_root(fixture.ctx(), |cx| cx.tokens.space.pad.control);
        let inner = sizes.reach.min(padding) / 2.0;
        let width = sizes.reach * 0.75;
        let inset = inner - width * (1.0 - fraction);
        let (rail, first) = rail_and_first(&fixture);
        thumb(&mut fixture, rail, first, Direction::Ltr);
        let from = Pos2::new(rail.right() - inset, rail.center().y);
        drag(&mut fixture, from, Vec2::new(sizes.rail_step + 10.0, 0.0));
        assert_eq!(steps(&workspace.borrow()), Some(2), "a drag from {inset} pt inside the edge widens the column by a step");
    }
}
