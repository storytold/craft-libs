//! Dock Panel returns a floated panel to the place it left: its own frame beside the same neighbour, at the split size
//! it had, also after the float closed and reopened.

use craft_behavior::Axis;
use craft_behavior::dock::{Layout, Node, PanelPlace, Permissions, SplitSize, Workspace};
use craft_theme::{Contrast, ControlSize, Mode, Variant};
use craft_ui::contract::{Role, ShowContainer as _, SizeLimits};
use craft_ui::docking::tree::FrameRules;
use craft_ui::docking::{DockCommands, DockGrid, DockScene, DockSizes, FloatSpace, actions};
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

/// Runs `command` on Library's tab menu as the dock does: over the workspace's layout and floated records.
fn run(workspace: &mut Workspace<usize>, command: DockCommands) {
    let sizes = with_cx(&egui::Context::default(), &tokens(Mode::Light, Contrast::Standard), Variant::SECONDARY, ControlSize::Md, DockSizes::style);
    let space = FloatSpace::new(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 825.0)), &sizes);
    let actions = {
        let scene = DockScene::new(workspace.layout(), &space, false, &allow).floated(workspace.floated());
        actions(&scene, command, &LIBRARY).expect("the command applies to Library")
    };
    workspace.apply_all(actions, false, allow).expect("the workspace takes the command's actions");
}

fn floats(workspace: &Workspace<usize>) -> bool {
    matches!(workspace.layout().place(&LIBRARY), Some(PanelPlace::Floating { .. }))
}

/// With the first body shown alone, a drag on a divider inside it edits that body and keeps the second body in the
/// layout: the edit goes back into the whole layout, not in its place.
#[trial]
fn a_divider_drag_in_a_first_body_shown_alone_keeps_the_second_body() {
    use craft_ui::contract::{Bind, Role, ShowContainer as _, SizeLimits};
    use craft_ui::docking::SplitArea;
    use craft_ui::docking::tree::FrameRules;
    use craft_ui::testing::Fixture;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    let first = Node::split(Axis::Y, SplitSize::Ratio(0.5), Node::tabs(vec![0usize], 0), Node::tabs(vec![1usize], 0));
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), first, Node::tabs(vec![2usize], 0));
    let start = Layout::new(Some(root), Vec::new());
    let layout = Rc::new(RefCell::new(start.clone()));
    let (bound, revision) = (layout.clone(), Rc::new(Cell::new(0u128)));
    let mut fixture = Fixture::new(move |ui| {
        // Body 2 needs more room than the area has, so the first body shows alone.
        let limits = |body: &usize| if *body == 2 { SizeLimits::at_least(vec2(10_000.0, 0.0)) } else { SizeLimits::default() };
        let mut layout = bound.borrow_mut();
        let before = layout.clone();
        SplitArea::new("Panels", Bind::bound(&mut *layout), FrameRules::new(&limits), revision.get()).first_alone_when_tight().show(ui, |_, _| ());
        if *layout != before {
            revision.set(revision.get() + 1);
        }
    });
    fixture.room(vec2(400.0, 300.0)).settle();
    let handles = fixture.by_role(Role::SPLITTER);
    let [handle] = handles.as_slice() else { panic!("the first body alone shows its own divider only: {}", handles.len()) };
    fixture.drag_at(handle.rect.center(), vec2(0.0, 40.0)).settle();
    let layout = layout.borrow();
    assert_ne!(*layout, start, "the drag edited the layout");
    assert!(layout.contains(&0) && layout.contains(&1) && layout.contains(&2), "every body stays in the layout: {:?}", layout.root);
}

/// `SplitterRest::Clear`: the splitter between two panes paints nothing at rest, so the gap's own fill shows, and its
/// accent line under the pointer as every splitter does. The default `Line` paints its line at rest.
#[trial]
fn a_clear_splitter_paints_no_line_at_rest_and_its_line_under_the_pointer() {
    use craft_ui::contract::{Bind, Role, ShowContainer as _, SizeLimits};
    use craft_ui::docking::tree::FrameRules;
    use craft_ui::docking::{SplitArea, SplitterRest};
    use craft_ui::testing::Fixture;

    // The visible lines painted along the handle: inside its rect, give or take a thick stroke's cap at each end.
    fn lines_in(shapes: &[egui::Shape], handle: Rect) -> usize {
        let seen = |color: egui::Color32| color.a() > 0;
        shapes
            .iter()
            .filter(|shape| handle.expand(4.0).contains_rect(shape.visual_bounding_rect()))
            .filter(|shape| match shape {
                egui::Shape::Path(path) => match path.stroke.color {
                    egui::epaint::ColorMode::Solid(color) => seen(color) && path.stroke.width > 0.0,
                    _ => true,
                },
                egui::Shape::LineSegment { stroke, .. } => seen(stroke.color) && stroke.width > 0.0,
                _ => false,
            })
            .count()
    }
    let shown = |rest: Option<SplitterRest>| {
        let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0usize], 0), Node::tabs(vec![1usize], 0));
        let mut layout = Layout::new(Some(root), Vec::new());
        let mut fixture = Fixture::new(move |ui| {
            let limits = |_: &usize| SizeLimits::default();
            SplitArea::new("Panels", Bind::bound(&mut layout), FrameRules::new(&limits), 0).show(ui, |_, _| ());
        });
        if let Some(rest) = rest {
            fixture.root_value(rest);
        }
        fixture.room(vec2(400.0, 300.0)).settle();
        let handles = fixture.by_role(Role::SPLITTER);
        let [handle] = handles.as_slice() else { panic!("one divider between the two panes: {}", handles.len()) };
        let handle = handle.rect;
        let rest = lines_in(&fixture.frame_shapes(), handle);
        fixture.frame(vec![egui::Event::PointerMoved(handle.center())]).settle();
        let hovered = lines_in(&fixture.frame_shapes(), handle);
        (rest, hovered)
    };
    let (rest, _) = shown(None);
    assert!(rest > 0, "the default splitter paints its line at rest");
    let (rest, hovered) = shown(Some(SplitterRest::Clear));
    assert_eq!(rest, 0, "a clear splitter paints no line at rest");
    assert!(hovered > 0, "a clear splitter paints its line under the pointer");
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

/// A stepped column that wraps tries only more columns than it has, though the content's height need not fall as its
/// width grows.
#[trial]
fn steps_above_for_height_tries_only_larger_counts() {
    let grid = DockGrid::new(40.0, 32.0, 6);
    // Heights at one to six columns, which do not fall steadily as the width grows.
    let heights = [500.0, 700.0, 1000.0, 400.0, 350.0, 300.0];
    let height = |width: f32| heights[usize::from(grid.steps_within(width)) - 1];
    assert_eq!(grid.steps_above_for_height(3, 640.0, height), 4, "a fit at one column does not stop the search");
    assert_eq!(grid.steps_above_for_height(1, 250.0, height), 6, "the most columns when none fits");
    assert_eq!(grid.steps_above_for_height(6, 640.0, height), 6, "a column at its most columns keeps them");
}
