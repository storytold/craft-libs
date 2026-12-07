//! Dock Panel returns a floated panel to the place it left: its own frame beside the same neighbour, at the split size
//! it had, also after the float closed and reopened.

use craft_behavior::Axis;
use craft_behavior::dock::{Layout, Node, PanelPlace, Permissions, SplitSize, Workspace};
use craft_theme::{Contrast, ControlSize, Mode, Variant};
use craft_ui::contract::{Role, ShowContainer as _, SizeLimits};
use craft_ui::docking::tree::FrameRules;
use craft_ui::docking::{DockCommands, DockGrid, DockScene, DockSizes, DockWords, FloatSpace, actions};
use craft_ui::docking::{SplitArea, SplitFramesCx as _};
use craft_ui::runtime::env::Env;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::style::{tokens, with_cx};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Pos2, Rect, vec2};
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

/// A pair whose second pane folds: the divider's fold button asks for the fold by click or Enter and starts no
/// resize, the folded pane takes no room, and a drag on the rest of the divider still resizes.
#[trial]
fn a_fold_hides_the_second_pane_and_a_click_or_enter_on_the_divider_asks_for_it_and_a_drag_still_resizes() {
    let size = Rc::new(Cell::new(SplitSize::Ratio(0.5)));
    let folded = Rc::new(Cell::new(false));
    let asked = Rc::new(RefCell::new(Vec::<bool>::new()));
    let rects = Rc::new(RefCell::new(Vec::<(usize, Rect)>::new()));
    let mut fixture = Fixture::new({
        let (size, folded, asked, rects) = (size.clone(), folded.clone(), asked.clone(), rects.clone());
        move |ui| {
            let limits = |_: &usize| SizeLimits::default();
            let pair = SplitArea::pair("Pair", Axis::X, (0, 1), size.get(), FrameRules::new(&limits), 0).fold_second(folded.get(), "Console");
            let area = pair.show(ui, |_, body| {
                *rects.borrow_mut() = body.group_frames::<usize>();
            });
            for event in area.output.pair_size() {
                if let Some(next) = event.value() {
                    size.set(*next);
                }
            }
            asked.borrow_mut().extend(area.output.fold);
        }
    });
    fixture.room(vec2(600.0, 200.0)).settle();
    let rect_of = |panel: usize| rects.borrow().iter().find(|(key, _)| *key == panel).map(|(_, rect)| *rect);
    let first = rect_of(0).expect("the first pane is shown");
    let second = rect_of(1).expect("the second pane is shown");
    let given = size.get();
    let words = DockWords::default();
    let hide_name = words.hide_pane.fill(&[("pane", "Console")]);
    let show_name = words.show_pane.fill(&[("pane", "Console")]);

    let hide = fixture.by_label(&hide_name).expect("the fold button is named for the pane it hides");
    fixture.click_at(hide.rect.center()).settle();
    assert_eq!(asked.borrow().as_slice(), [true], "a click on the fold button asks to fold");
    assert_eq!(size.get(), given, "a click on the fold button starts no resize");
    assert!(rect_of(1).is_some(), "the area folds nothing itself; the host hands the state back");

    folded.set(true);
    asked.borrow_mut().clear();
    fixture.settle();
    assert!(rect_of(1).is_none_or(|rect| rect.area() <= 0.0), "the folded pane takes no room");
    let widened = rect_of(0).expect("the first pane is shown");
    assert!(widened.right() > second.center().x, "the first pane takes the room the folded one left");

    assert!(fixture.by_label(&show_name).is_some(), "the fold button's name follows the state");
    // The click left focus on the button, so the walk starts again from the divider.
    let handle = fixture.by_role(Role::SPLITTER).into_iter().next().expect("the divider is exposed");
    fixture.access(AccessActionKind::Focus, &handle);
    fixture.idle(2);
    let on_fold = |fixture: &Fixture| {
        let tree = fixture.tree();
        tree.name_of(craft_ui::testing::access::focused_key(tree)) == Some(show_name.as_str())
    };
    assert!(!on_fold(&fixture), "focus starts on the divider");
    for _ in 0..3 {
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        if on_fold(&fixture) {
            break;
        }
    }
    assert!(on_fold(&fixture), "the fold button is its own Tab stop");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(asked.borrow().as_slice(), [false], "Enter on the focused fold button asks to unfold");

    folded.set(false);
    asked.borrow_mut().clear();
    fixture.settle();
    let divider = fixture.by_role(Role::SPLITTER).first().expect("the divider is exposed").rect;
    let rest = divider.center() + vec2(0.0, divider.height() / 4.0);
    fixture.drag_at(rest, vec2(-100.0, 0.0)).settle();
    assert!(rect_of(0).expect("the first pane is shown").width() < first.width(), "a drag on the rest of the divider still resizes");
    assert!(asked.borrow().is_empty(), "a drag asks for no fold");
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
