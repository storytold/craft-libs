//! Dock Panel returns a floated panel to the place it left: its own frame beside the same neighbour, at the split size
//! it had, also after the float closed and reopened.

use craft_behavior::Axis;
use craft_behavior::dock::{Layout, Node, PanelPlace, Permissions, SplitSize, Workspace};
use craft_theme::{Contrast, ControlSize, Mode, Variant};
use craft_ui::docking::{DockCommands, DockScene, DockSizes, FloatSpace, actions};
use craft_ui::testing::style::{tokens, with_cx};
use craft_ui::testing::trial;
use egui::{Pos2, Rect, vec2};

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
