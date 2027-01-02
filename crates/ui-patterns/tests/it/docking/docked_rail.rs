//! A docked tool rail too short for its tools: its scroll bar at rest and the dock column's edge each take the pointer.

use craft_behavior::Axis;
use craft_behavior::dock::{Column, DockEdge, Floating, Group, Layout, Node, Permissions, SplitSize, Workspace};
use craft_theme::{AppSizes, ColorToken, ModeChoice, Rgba, SizeValue};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, MemoView, Props as _, Role, Show as _, ShowContainer as _, Tracked};
use craft_ui::docking::{DockConfig, DockGrid, DockPanels, DockSizes, DragUnit, GroupAt, GroupDrag, GroupGrip, PanelKey, PanelSpec, PanelSpecs};
use craft_ui::layout_components::Stack;
use craft_ui::patterns::dock::DockArea;
use craft_ui::rails::{LastUsed, RailTool, ToolRail, ToolSlot};
use craft_ui::runtime::commands::EditCommands;
use craft_ui::runtime::drag;
use craft_ui::runtime::env::{Direction, RootEnv, with_env};
use craft_ui::style::StyleCx;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const RAIL: usize = 1;
const CANVAS: usize = 2;
const OTHER: usize = 3;

/// More tools than one column of the room shows.
const TOOLS: u8 = 20;

const ROOM: Vec2 = Vec2::new(600.0, 300.0);

/// The workspace a trial's dock shows and changes.
type Shared = Rc<RefCell<Arc<Workspace<usize>>>>;

#[derive(craft_ui::contract::PlainData)]
struct Specs {
    tools: u8,
    /// The rail is the app's own egui code (`PanelSpec::host_body`).
    host_body: bool,
}

impl PanelSpecs<usize> for Specs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        match *panel {
            RAIL => {
                let spec = PanelSpec::new("Toolbar").grid(DockGrid::rail(usize::from(self.tools)));
                if self.host_body { spec.host_body() } else { spec }
            }
            CANVAS => PanelSpec::new("Canvas").canvas(),
            _ => PanelSpec::new("Other panel"),
        }
    }

    fn permissions(&self, panel: &usize) -> Permissions {
        // A drop on the canvas takes no place there, so it floats.
        if *panel == CANVAS { Permissions::PROTECTED } else { Permissions::ALL }
    }
}

/// How the host shows the rail's group.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hosted {
    /// In the dock's tree.
    InTree,
    /// After the tree, in the rect the tree reserves.
    Apart,
    /// The dock shows it, as a group with tabs.
    ByDock,
}

/// The buttons under a rail's tools.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Footer {
    /// This many buttons, one under the other.
    Shows(usize),
    /// This many buttons, a count the shown footer keeps in memory under its own id and every run reads from there, as
    /// a section that keeps whether it is open does.
    Keeps(usize),
}

impl Footer {
    fn show(self, ui: &mut Ui) {
        let count = match self {
            Footer::Shows(count) => count,
            Footer::Keeps(count) => {
                let key = ui.scope_id().with("buttons");
                if ui.is_visible() {
                    ui.ctx().data_mut(|data| data.insert_temp(key, count));
                }
                ui.ctx().data(|data| data.get_temp::<usize>(key)).unwrap_or(1)
            }
        };
        if count == 0 {
            return;
        }
        Stack::new().show(ui, |ui, _| {
            for _ in 0..count {
                Button::new("More").show(ui);
            }
        });
    }
}

struct Panels {
    hosted: Hosted,
    slots: Tracked<Vec<ToolSlot<u8>>>,
    last: Tracked<LastUsed<u8>>,
    footer: Footer,
    /// The version of every panel's content (`DockPanels::content`).
    version: Option<u64>,
    /// The rect of the canvas's group, noted as it shows.
    canvas: Rc<Cell<Rect>>,
    /// The rect of the rail's view, noted as it shows.
    rail: Rc<Cell<Rect>>,
}

impl Panels {
    /// Returns the panels of a rail of `tools` tools with no footer and no version, shown as `hosted`.
    fn new(tools: u8, hosted: Hosted) -> Panels {
        let slots = (0..tools).map(|id| ToolSlot::new(u32::from(id), vec![RailTool::new(id, EditCommands::Undo)])).collect();
        Panels {
            hosted,
            slots: Tracked::new(slots),
            last: Tracked::new(LastUsed::default()),
            footer: Footer::Shows(0),
            version: None,
            canvas: Rc::new(Cell::new(Rect::NOTHING)),
            rail: Rc::new(Cell::new(Rect::NOTHING)),
        }
    }
}

impl DockPanels<usize> for Panels {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn content(&self, _: &usize) -> Option<u64> {
        self.version
    }

    fn group_view(&mut self, panels: &[usize], _: usize, ui: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        if !panels.contains(&RAIL) {
            if panels == [CANVAS]
                && let GroupAt::Show(rect) = at
            {
                self.canvas.set(rect);
            }
            return None;
        }
        if self.hosted == Hosted::ByDock {
            return None;
        }
        let footer = self.footer;
        let rail = ToolRail::new("Toolbar", &self.slots, &0u8, &self.last).bar_at_rest();
        match at {
            GroupAt::Measure(width) => Some(rail.measure_rail(ui, width, |ui, _| footer.show(ui)).y),
            GroupAt::Show(rect) => {
                rail.show_rail(ui, |ui, _| footer.show(ui));
                self.rail.set(rect);
                Some(rect.height())
            }
        }
    }

    fn group_view_apart(&self, panels: &[usize], _: usize) -> bool {
        self.hosted == Hosted::Apart && panels.contains(&RAIL)
    }
}

/// Returns a dock with a one-column rail on its start edge and the dock's workspace.
fn docked(direction: Direction, hit_target: Option<f32>) -> (Fixture, Shared) {
    let dock = Node::dock(DockEdge::Start, vec![Column::new(vec![Group::new(vec![RAIL], 0)]).with_steps(1)]);
    let root = Node::split(Axis::X, SplitSize::FixedFirst(120.0), dock, Node::tabs(vec![CANVAS], 0));
    let (fixture, workspace, _) = area(root, (TOOLS, Hosted::InTree), direction, hit_target);
    (fixture, workspace)
}

/// Returns the dock area of `root` with a rail of `tools` tools shown as `hosted`, its workspace and the rect its canvas
/// shows in.
fn area(root: Node<usize>, (tools, hosted): (u8, Hosted), direction: Direction, hit_target: Option<f32>) -> (Fixture, Shared, Rc<Cell<Rect>>) {
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let (held, specs) = (Rc::clone(&workspace), Tracked::new(Specs { tools, host_body: false }));
    let mut panels = Panels::new(tools, hosted);
    let canvas = Rc::clone(&panels.canvas);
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
    (fixture, workspace, canvas)
}

/// The rects of the rail's tools, those inside `row`.
fn tools_in(fixture: &Fixture, row: Rect) -> Vec<Rect> {
    let buttons = fixture.by_role(Role::BUTTON).into_iter().map(|button| button.rect);
    buttons.filter(|tool| tool.width() > 1.0 && (tool.width() - tool.height()).abs() < 1.0 && row.expand(0.5).contains_rect(*tool)).collect()
}

/// A rail docked above or below the canvas is as tall as its row of tools, with the same margin above and below them: no
/// strip of its own lies on top of them. Its grip stands at the start of the row and drags the rail.
#[trial]
fn a_rail_docked_above_or_below_the_canvas_is_a_row_as_tall_as_its_tools() {
    let tools = 5;
    for direction in [Direction::Ltr, Direction::Rtl] {
        for above in [true, false] {
            let leaf = |panel| Node::tabs(vec![panel], 0);
            let (first, second) = if above { (leaf(RAIL), leaf(CANVAS)) } else { (leaf(CANVAS), leaf(RAIL)) };
            let (mut fixture, _, canvas) = area(Node::split(Axis::Y, SplitSize::Ratio(0.5), first, second), (tools, Hosted::InTree), direction, None);
            let (sizes, canvas) = (DockSizes::of(fixture.ctx()), canvas.get());
            let row = if above {
                Rect::from_min_max(Pos2::ZERO, Pos2::new(ROOM.x, canvas.top() - sizes.gap))
            } else {
                Rect::from_min_max(Pos2::new(0.0, canvas.bottom() + sizes.gap), ROOM.to_pos2())
            };
            let shown = tools_in(&fixture, row);
            assert_eq!(shown.len(), usize::from(tools), "{direction:?}, above {above}: the row {row:?} shows every tool");
            let (top, bottom) = (shown[0].top() - row.top(), row.bottom() - shown[0].bottom());
            assert!((top - bottom).abs() <= 1.0, "{direction:?}, above {above}: {top} over the tools and {bottom} under them");
            let start = if direction == Direction::Rtl { row.right() - sizes.grip / 2.0 } else { row.left() + sizes.grip / 2.0 };
            fixture.drag_hold_at(Pos2::new(start, row.center().y), Vec2::new(0.0, 60.0));
            let unit = drag::active::<GroupDrag<usize>>(fixture.ctx()).map(|drag| drag.unit.clone());
            assert_eq!(unit, Some(DragUnit::Group(RAIL)), "{direction:?}, above {above}: the start of the row drags the rail");
        }
    }
}

/// The whole row of a flat rail, its grip too, has the tool bar's colour when a theme gives that one of its own.
#[trial]
fn a_flat_rails_row_has_the_tool_bars_colour_under_its_grip() {
    let (chrome, tool_bar) = (egui::Color32::from_rgb(0x30, 0x34, 0x3c), egui::Color32::from_rgb(0x16, 0x2a, 0x66));
    let base = craft_theme::builtins().iter().find(|theme| theme.id.as_str() == craft_theme::SUITE_DEFAULT);
    let mut theme = base.expect("the suite's default theme").clone();
    let set = [(ColorToken::SurfaceChrome, chrome), (ColorToken::SurfaceToolBar, tool_bar)];
    theme.pins.dark.colors.extend(set.map(|(token, color)| (token, Rgba(color.to_array()))));
    let (mut fixture, _, canvas) = area(rail_over_canvas(), (5, Hosted::InTree), Direction::Ltr, None);
    fixture.root(RootEnv::new().library_theme(Arc::new(theme)).mode(ModeChoice::Dark)).settle();
    let sizes = DockSizes::of(fixture.ctx());
    let grip = Rect::from_min_max(Pos2::ZERO, Pos2::new(sizes.grip, canvas.get().top() - sizes.gap)).shrink(1.0);
    let fill = fixture.frame_shapes().into_iter().rev().find_map(|shape| match shape {
        egui::Shape::Rect(part) if part.fill.a() == u8::MAX && part.rect.contains_rect(grip) => Some(part.fill),
        _ => None,
    });
    assert_eq!(fill, Some(tool_bar), "the grip at {grip:?}");
}

/// A docked row too narrow for its tools gets as tall as the rows they take, so all of them show.
#[trial]
fn a_docked_row_of_more_tools_than_it_is_wide_takes_a_second_row() {
    for hosted in [Hosted::InTree, Hosted::Apart] {
        let root = Node::split(Axis::Y, SplitSize::Ratio(0.1), Node::tabs(vec![RAIL], 0), Node::tabs(vec![CANVAS], 0));
        let (fixture, _, canvas) = area(root, (TOOLS, hosted), Direction::Ltr, None);
        let row = Rect::from_min_max(Pos2::ZERO, Pos2::new(ROOM.x, canvas.get().top()));
        let shown = tools_in(&fixture, row);
        assert_eq!(shown.len(), usize::from(TOOLS), "{hosted:?}: every tool shows in {row:?}");
        assert!(shown[usize::from(TOOLS) - 1].top() > shown[0].bottom(), "{hosted:?}: the last tools stand in a second row: {shown:?}");
    }
}

/// What a host's memoized view of the dock shows. Nothing it reads changes in a trial.
#[derive(craft_ui::contract::MemoProps)]
struct DockView<'a> {
    revision: u64,
    #[memo_props(covered_by = "revision", reason = "the workspace changes in no trial that shows this view")]
    workspace: &'a mut Arc<Workspace<usize>>,
    #[memo_props(covered_by = "revision", reason = "the specs are fixed in a trial")]
    specs: &'a Tracked<Specs>,
    #[memo_props(covered_by = "revision", reason = "the panels are fixed in a trial")]
    panels: &'a mut Panels,
}

fn dock_view(props: &mut DockView<'_>, ui: &mut Ui) {
    let _ = DockArea::new("Dock", Bind::bound(props.workspace), props.specs, props.panels, DockConfig::default()).show(ui);
}

/// Returns the rail above the canvas, each with half of the height.
fn rail_over_canvas() -> Node<usize> {
    Node::split(Axis::Y, SplitSize::Ratio(0.5), Node::tabs(vec![RAIL], 0), Node::tabs(vec![CANVAS], 0))
}

/// Returns the height of the row of a rail of five tools docked above the canvas, shown by `panels`, in a memoized view
/// where `memoized` is set.
fn row_height(mut panels: Panels, host_body: bool, memoized: bool) -> f32 {
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(rail_over_canvas()), Vec::new())));
    let specs = Tracked::new(Specs { tools: 5, host_body });
    let canvas = Rc::clone(&panels.canvas);
    let mut fixture = Fixture::new(move |ui| {
        let mut props = DockView { revision: 0, workspace: &mut workspace, specs: &specs, panels: &mut panels };
        if memoized {
            let _ = MemoView::new("dock", props, dock_view).show(ui);
        } else {
            dock_view(&mut props, ui);
        }
    });
    fixture.room(ROOM).settle();
    canvas.get().top() - DockSizes::of(fixture.ctx()).gap
}

/// A footer that keeps its state in memory under its own id is measured with that state: the row is as tall as the
/// footer shows, in the dock's tree and apart from it, and also where the rail is the app's own egui code.
#[trial]
fn a_docked_row_counts_the_state_its_footer_keeps_by_id() {
    for hosted in [Hosted::InTree, Hosted::Apart] {
        for host_body in [false, true] {
            let row = |footer| row_height(Panels { footer, ..Panels::new(5, hosted) }, host_body, false);
            let (one, three, kept) = (row(Footer::Shows(1)), row(Footer::Shows(3)), row(Footer::Keeps(3)));
            assert!(three > one + 1.0, "{hosted:?}, host body {host_body}: three buttons make a taller row: {one} to {three}");
            assert!((kept - three).abs() <= 1.0, "{hosted:?}, host body {host_body}: the row is {kept} tall, its content {three}");
        }
    }
}

/// A dock that keeps its windows in the app window, with a rail that is the app's own egui code and keeps its footer's
/// state by id.
struct HostRail {
    fixture: Fixture,
    workspace: Shared,
    /// The rect of the canvas's group.
    canvas: Rc<Cell<Rect>>,
    /// The rect of the rail's view.
    rail: Rc<Cell<Rect>>,
}

impl HostRail {
    /// Returns the settled dock of `layout` with the rail shown as `hosted`.
    fn new(layout: Layout<usize>, hosted: Hosted) -> HostRail {
        let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
        let (held, specs) = (Rc::clone(&workspace), Tracked::new(Specs { tools: 5, host_body: true }));
        let mut panels = Panels { footer: Footer::Keeps(3), ..Panels::new(5, hosted) };
        let (canvas, rail) = (Rc::clone(&panels.canvas), Rc::clone(&panels.rail));
        let mut fixture = Fixture::new(move |ui| {
            let mut shown = held.borrow().clone();
            let _ = DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut panels, DockConfig::default().native_windows(false)).show(ui);
            *held.borrow_mut() = shown;
        });
        fixture.room(Vec2::new(900.0, 700.0)).settle();
        HostRail { fixture, workspace, canvas, rail }
    }

    /// Shows `layout` and returns the rect the rail takes in it.
    fn relayout(&mut self, layout: Layout<usize>) -> Rect {
        *self.workspace.borrow_mut() = Arc::new(Workspace::new(layout));
        self.settle()
    }

    /// Settles and returns the rect the rail shows in, `Rect::NOTHING` where it does not show.
    fn settle(&mut self) -> Rect {
        self.rail.set(Rect::NOTHING);
        self.fixture.idle(1).settle();
        self.rail.get()
    }
}

/// A rail that is the app's own egui code moves from a row to a window and back. The window measures it on another
/// layer than it shows on, and the row it comes back to is as tall as before, with the state its footer keeps.
#[trial]
fn a_host_rail_moves_to_a_window_and_back_to_its_row() {
    for hosted in [Hosted::InTree, Hosted::Apart] {
        let row = || Layout::new(Some(rail_over_canvas()), Vec::new());
        let at = Rect::from_min_size(Pos2::new(300.0, 100.0), Vec2::new(80.0, 300.0));
        let window = Floating::new(1, Column::new(vec![Group::new(vec![RAIL], 0)]).with_steps(1), at);
        let mut dock = HostRail::new(row(), hosted);
        let docked = dock.canvas.get().top();

        let floating = dock.relayout(Layout::new(Some(Node::tabs(vec![CANVAS], 0)), vec![window]));
        assert!(floating.left() >= at.left() - 1.0, "{hosted:?}: the rail shows in its window: {floating:?}");
        assert!(floating.height() > floating.width(), "{hosted:?}: the rail stands upright in its window: {floating:?}");

        let back = dock.relayout(row());
        assert!(back.width() > floating.width() + 1.0, "{hosted:?}: the rail lies in its row again: {back:?}");
        let top = dock.canvas.get().top();
        assert!((top - docked).abs() <= 1.0, "{hosted:?}: the row ends at {top}, and at {docked} before the rail left it");
    }
}

/// The flyout of a rail that is the app's own egui code measures the rail on the layer it shows on, and a drag of the
/// rail's icon measures it for a window while that flyout is open.
#[trial]
fn a_host_rail_dragged_by_its_icon_leaves_its_open_flyout_for_a_window() {
    let column = Column::new(vec![Group::new(vec![RAIL], 0), Group::new(vec![OTHER], 0)]).with_iconic(true);
    let root = Node::split(Axis::X, SplitSize::FixedFirst(120.0), Node::dock(DockEdge::Start, vec![column]), Node::tabs(vec![CANVAS], 0));
    let mut dock = HostRail::new(Layout::new(Some(root), Vec::new()), Hosted::InTree);
    assert_eq!(dock.rail.get(), Rect::NOTHING, "a collapsed column shows the rail's icon alone");
    let icon = dock.fixture.by_label("Toolbar").expect("the rail's icon").rect;
    dock.fixture.click_at(icon.center());
    let flyout = dock.settle();
    assert!(flyout.left() >= icon.right(), "the rail shows in the flyout beside its icon: {flyout:?}");

    let to = Pos2::new(500.0, 300.0);
    dock.fixture.drag_hold_at(icon.center(), to - icon.center()).release_at(to);
    let floating = dock.settle();
    let workspace = dock.workspace.borrow().clone();
    let steps: Vec<_> = workspace.layout().floating.iter().map(|window| (window.contains(&RAIL), window.column.steps)).collect();
    assert_eq!(steps, [(true, Some(1))], "the rail floats in a window of its own at one step");
    assert!(floating.is_positive(), "the rail shows in its window: {floating:?}");
    assert!(floating.width() < flyout.width(), "the window is as wide as the rail's step: {floating:?} from {flyout:?}");
}

/// A dock in a host's memoized view takes the height its rail measured: the view runs again in the next pass.
#[trial]
fn a_rail_docked_in_a_memoized_view_makes_a_row_as_tall_as_its_tools() {
    for hosted in [Hosted::InTree, Hosted::Apart] {
        let row = |memoized| row_height(Panels { version: Some(0), ..Panels::new(5, hosted) }, false, memoized);
        let (plain, memoized) = (row(false), row(true));
        assert!(plain < ROOM.y / 4.0, "{hosted:?}: the row is {plain} tall, less than its split's half");
        assert!((memoized - plain).abs() <= 1.0, "{hosted:?}: the row is {memoized} tall in a memoized view and {plain} outside one");
    }
}

/// A rail the host leaves to the dock shows in a group with tabs, which keeps the share of the height its split gives it.
#[trial]
fn a_rail_the_dock_shows_itself_keeps_the_height_of_its_split() {
    let root = Node::split(Axis::Y, SplitSize::Ratio(0.5), Node::tabs(vec![RAIL], 0), Node::tabs(vec![CANVAS], 0));
    let (_fixture, _, canvas) = area(root, (TOOLS, Hosted::ByDock), Direction::Ltr, None);
    assert!((canvas.get().top() - ROOM.y / 2.0).abs() < ROOM.y / 10.0, "the canvas starts halfway down: {:?}", canvas.get());
}

/// A rail above its neighbor in a narrow column has more rows than columns: it keeps the height of its split, which is
/// less than its tools need, and its grip stays on top.
#[trial]
fn an_upright_rail_above_its_neighbor_keeps_its_height_and_its_grip_on_top() {
    let column = Node::split(Axis::Y, SplitSize::Ratio(0.5), Node::tabs(vec![RAIL], 0), Node::tabs(vec![OTHER], 0));
    let root = Node::split(Axis::X, SplitSize::FixedFirst(80.0), column, Node::tabs(vec![CANVAS], 0));
    let (mut fixture, _, _) = area(root, (TOOLS, Hosted::InTree), Direction::Ltr, None);
    let grip = DockSizes::of(fixture.ctx()).grip;
    let (rail, _) = rail_and_first(&fixture);
    assert!((rail.bottom() - ROOM.y / 2.0).abs() < ROOM.y / 10.0, "the rail ends halfway down: {rail:?}");
    assert!(rail.top() >= grip, "the grip is above the tools: {rail:?}");
    fixture.drag_hold_at(Pos2::new(rail.center().x, grip / 2.0), Vec2::new(200.0, 0.0));
    let unit = drag::active::<GroupDrag<usize>>(fixture.ctx()).map(|drag| drag.unit.clone());
    assert_eq!(unit, Some(DragUnit::Group(RAIL)), "the strip on top drags the rail");
}

/// A rail sharing a tab group keeps the height saved for the split, even while the rail is active.
#[trial]
fn a_rail_sharing_a_tab_group_keeps_the_height_of_its_split() {
    let root = Node::split(Axis::Y, SplitSize::Ratio(0.5), Node::tabs(vec![RAIL, OTHER], 0), Node::tabs(vec![CANVAS], 0));
    let (fixture, _, canvas) = area(root, (5, Hosted::InTree), Direction::Ltr, None);
    assert!(!fixture.by_role(Role::TOOLBAR).is_empty(), "the active rail shows");
    assert!((canvas.get().top() - ROOM.y / 2.0).abs() < ROOM.y / 10.0, "the canvas starts halfway down: {:?}", canvas.get());
}

/// The marks follow the grip's placement even when the strip is longer across the other axis.
#[trial]
fn a_rail_grip_paints_its_marks_along_the_requested_axis() {
    for (down, size) in [(false, Vec2::new(36.0, 48.0)), (true, Vec2::new(48.0, 36.0))] {
        let strip = Rect::from_min_size(Pos2::new(40.0, 40.0), size);
        let mut fixture = Fixture::new(move |ui| {
            GroupGrip::new(DragUnit::Group(RAIL), PanelKey::of(&RAIL)).label("Toolbar").ticks(true).ticks_down(down).show_at(ui, strip);
        });
        fixture.room(ROOM).settle();
        let ink = StyleCx::with_root(fixture.ctx(), |cx| cx.color(cx.tokens.color.line.grip).egui());
        let marks = fixture
            .frame_shapes()
            .into_iter()
            .find_map(|shape| {
                let egui::Shape::Mesh(mesh) = &shape else { return None };
                let rect = shape.visual_bounding_rect();
                (strip.contains_rect(rect) && mesh.vertices.len() > 4 && mesh.vertices.iter().all(|vertex| vertex.color == ink)).then_some(rect)
            })
            .expect("the strip shows its marks");
        let (along, across) = if down { (marks.height(), marks.width()) } else { (marks.width(), marks.height()) };
        assert!(along > across, "the marks in {strip:?} run along {marks:?}, down {down}");
    }
}

/// A rail docked beside the canvas keeps the whole height and the grip on top of its columns.
#[trial]
fn a_rail_docked_beside_the_canvas_keeps_its_height_and_its_grip_on_top() {
    let root = Node::split(Axis::X, SplitSize::FixedFirst(80.0), Node::tabs(vec![RAIL], 0), Node::tabs(vec![CANVAS], 0));
    let (mut fixture, _, canvas) = area(root, (TOOLS, Hosted::InTree), Direction::Ltr, None);
    let grip = DockSizes::of(fixture.ctx()).grip;
    let (rail, _) = rail_and_first(&fixture);
    assert!((canvas.get().height() - ROOM.y).abs() < 1.0, "the rail does not hold the canvas low: {:?}", canvas.get());
    assert!(rail.top() >= grip && rail.bottom() > ROOM.y - 1.0, "the rail reaches the foot under its grip: {rail:?}");
    fixture.drag_hold_at(Pos2::new(rail.center().x, grip / 2.0), Vec2::new(200.0, 0.0));
    let unit = drag::active::<GroupDrag<usize>>(fixture.ctx()).map(|drag| drag.unit.clone());
    assert_eq!(unit, Some(DragUnit::Group(RAIL)), "the strip on top drags the rail");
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
