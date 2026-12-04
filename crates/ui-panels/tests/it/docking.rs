//! Dock Panel returns a floated panel to the place it left: its own frame beside the same neighbour, at the split size
//! it had, also after the float closed and reopened.

use craft_behavior::Axis;
use craft_behavior::dock::{Layout, Node, PanelPlace, Permissions, SplitSize, Workspace};
use craft_theme::{Contrast, ControlSize, Mode, Variant};
use craft_ui::contract::{Role, ShowContainer as _, SizeLimits};
use craft_ui::docking::tree::FrameRules;
use craft_ui::docking::{DockCommands, DockScene, DockSizes, DockTo, DragUnit, FloatSpace, actions, dock_states, move_actions};
use craft_ui::docking::{SplitArea, SplitFramesCx as _};
use craft_ui::runtime::env::Env;
use craft_ui::testing::style::{tokens, with_cx};
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const EXPLORER: usize = 1;
const LIBRARY: usize = 2;

fn allow(_: &usize) -> Permissions {
    Permissions::ALL
}

/// Explorer above Library, Explorer taking a little over a third.
fn workspace() -> Workspace<usize> {
    let root = Node::split(Axis::Y, SplitSize::Ratio(0.36), Node::tabs(vec![EXPLORER], 0), Node::tabs(vec![LIBRARY], 0));
    Workspace::new(Layout::new(Some(root), Vec::new()))
}

fn space() -> FloatSpace<usize> {
    let sizes = with_cx(&egui::Context::default(), &tokens(Mode::Light, Contrast::Standard), Variant::SECONDARY, ControlSize::Md, DockSizes::style);
    FloatSpace::new(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 825.0)), &sizes)
}

/// Runs `command` on Library's tab menu as the dock does: over the workspace's layout and floated records.
fn run(workspace: &mut Workspace<usize>, command: DockCommands) {
    let space = space();
    let actions = {
        let scene = DockScene::new(workspace.layout(), &space, false, &allow).floated(workspace.floated());
        actions(&scene, command, &LIBRARY).expect("the command applies to Library")
    };
    workspace.apply_all(actions, false, allow).expect("the workspace takes the command's actions");
}

fn floats(workspace: &Workspace<usize>) -> bool {
    matches!(workspace.layout().place(&LIBRARY), Some(PanelPlace::Floating { .. }))
}

#[trial]
fn dock_panel_returns_a_floated_panel_to_its_own_split() {
    let mut workspace = workspace();
    let docked = workspace.layout().clone();
    run(&mut workspace, DockCommands::FloatPanel);
    assert!(floats(&workspace));
    run(&mut workspace, DockCommands::DockPanel);
    assert_eq!(workspace.layout().root, docked.root, "Library is back below Explorer in its own frame, at the split size it had");
    assert!(workspace.layout().floating.is_empty(), "its window closes");
}

/// A pair sized in points: a drag past a pane's limit stops at it, keeps the unit, and a double click on the divider
/// asks for a reset without moving it.
#[trial]
fn a_pair_keeps_each_pane_its_least_size_and_a_double_click_asks_for_reset() {
    let size = Rc::new(Cell::new(SplitSize::FixedFirst(120.0)));
    let rects = Rc::new(RefCell::new(Vec::<(usize, Rect)>::new()));
    let least = Rc::new(Cell::new(0.0_f32));
    let resets = Rc::new(RefCell::new(Vec::<Vec<bool>>::new()));
    let mut fixture = Fixture::new({
        let (size, rects, least, resets) = (size.clone(), rects.clone(), least.clone(), resets.clone());
        move |ui| {
            let floor = Env::of(ui).tokens.size.control.md;
            least.set(floor);
            let limits = move |_: &usize| SizeLimits::at_least(vec2(floor, floor));
            let revision = u128::from(floor.to_bits());
            let area = SplitArea::pair("Pair", Axis::X, (0, 1), size.get(), FrameRules::new(&limits), revision).show(ui, |_, body| {
                *rects.borrow_mut() = body.group_frames::<usize>();
            });
            for event in area.output.pair_size() {
                if let Some(next) = event.value() {
                    size.set(*next);
                }
            }
            resets.borrow_mut().extend(area.output.reset);
        }
    });
    fixture.room(vec2(600.0, 200.0)).settle();
    let width = |panel: usize| rects.borrow().iter().find(|(key, _)| *key == panel).map(|(_, rect)| rect.width()).expect("the pane is shown");
    let divider = |fixture: &Fixture| fixture.by_role(Role::SPLITTER).first().expect("the divider is exposed").center();
    let given = width(0);
    fixture.drag_at(divider(&fixture), vec2(1000.0, 0.0)).settle();
    assert!(width(0) > given, "the drag widens the first pane");
    assert!(width(1) >= least.get() - 0.5, "the second pane keeps its least size: {}", width(1));
    assert!(matches!(size.get(), SplitSize::FixedFirst(_)), "a drag keeps the points: {:?}", size.get());
    fixture.drag_at(divider(&fixture), vec2(-1000.0, 0.0)).settle();
    assert!(width(0) < given, "the drag narrows the first pane");
    assert!(width(0) >= least.get() - 0.5, "the first pane keeps its least size: {}", width(0));
    assert!(matches!(size.get(), SplitSize::FixedFirst(_)), "a drag keeps the points: {:?}", size.get());
    assert!(resets.borrow().is_empty(), "a drag asks for no reset");
    let held = size.get();
    let at = divider(&fixture);
    fixture.click_at(at).click_at(at);
    assert_eq!(resets.borrow().as_slice(), [Vec::<bool>::new()], "a double click asks for a reset of the pair's split");
    assert_eq!(size.get(), held, "the area moves nothing; the host sets the default back");
}

#[trial]
fn dock_panel_returns_a_closed_and_reopened_float_to_its_own_split() {
    let mut workspace = workspace();
    let docked = workspace.layout().clone();
    run(&mut workspace, DockCommands::FloatPanel);
    run(&mut workspace, DockCommands::ClosePanel);
    assert!(workspace.layout().place(&LIBRARY).is_none());
    workspace.set_visible(LIBRARY, true, None, false, allow).expect("Library reopens");
    assert!(floats(&workspace), "a panel closed while floating reopens floating");
    run(&mut workspace, DockCommands::DockPanel);
    assert_eq!(workspace.layout().root, docked.root, "Library is back below Explorer in its own frame, at the split size it had");
    assert!(workspace.layout().floating.is_empty(), "its window closes");
}

/// Whether Library's tab menu offers Float and Float Tab Group.
fn floats_offered(workspace: &Workspace<usize>) -> (bool, bool) {
    let space = space();
    let states = dock_states(&DockScene::new(workspace.layout(), &space, false, &allow), &LIBRARY);
    let enabled = |command| states.iter().any(|(c, state)| *c == command && state.is_enabled());
    (enabled(DockCommands::FloatPanel), enabled(DockCommands::FloatGroup))
}

#[trial]
fn float_is_off_for_a_panel_or_group_that_floats_alone_in_its_window() {
    let mut workspace = workspace();
    assert_eq!(floats_offered(&workspace), (true, true), "a docked panel and its group float");
    run(&mut workspace, DockCommands::FloatPanel);
    assert_eq!(floats_offered(&workspace), (false, false), "Library already floats alone in its window");
    let joins = {
        let space = space();
        let scene = DockScene::new(workspace.layout(), &space, false, &allow);
        move_actions(&scene, &DragUnit::Panel(EXPLORER), DockTo::tabs(LIBRARY, None)).expect("Explorer joins Library's tabs")
    };
    workspace.apply_all(joins, false, allow).expect("the workspace takes the move");
    assert_eq!(floats_offered(&workspace), (true, false), "Library can leave its group, but the group is the whole window");
}
