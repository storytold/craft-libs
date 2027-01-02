//! Dock Panel returns a floated panel to the place it left: its own frame beside the same neighbour, at the split size
//! it had, also after the float closed and reopened.

use craft_behavior::Axis;
use craft_behavior::dock::{Action, Column, DockEdge, DockError, Floating, Group, Layout, Node, PanelPlace, Permissions, SplitSize, Workspace};
use craft_host::target::ShellInfo;
use craft_theme::{Contrast, ControlSize, Mode, Variant};
use craft_ui::contract::{Bind, Component, ContainerStyle, Looks, Numeric, Props as _, Role, ShowContainer as _, SizeLimits};
use craft_ui::controls::disclosure::DisclosureStyle;
use craft_ui::docking::stack::{StackSection, StackSections};
use craft_ui::docking::tree::{FrameRules, frames};
use craft_ui::docking::{
    DockColumn, DockCommands, DockConfig, DockGrid, DockScene, DockSizes, DockTo, DockWords, DragUnit, FloatSpace, FloatingGroup, IconicColumn,
    PanelSpec, SplitArea, SplitFramesCx as _, WindowColumn, actions, dock_states, move_actions,
};
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::env::{Env, Overrides, with_env};
use craft_ui::sections::{HeaderAction, TitleRow, TitleRowStyle};
use craft_ui::style::{Adjust, RuleLook, RuleWidth, TypeRole};
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::memory::global;
use craft_ui::testing::style::{tokens, with_cx};
use craft_ui::testing::windows::FakeSystem;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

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

fn sizes() -> DockSizes {
    with_cx(&egui::Context::default(), &tokens(Mode::Light, Contrast::Standard), Variant::SECONDARY, ControlSize::Md, DockSizes::style)
}

fn divider_number(fixture: &Fixture, divider: &Target) -> Numeric {
    fixture.tree().numeric_of(divider.node).expect("the divider has a numeric range")
}

fn space() -> FloatSpace<usize> {
    FloatSpace::new(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 825.0)), &sizes())
}

/// Where the dock opens OS windows, a floated panel gets the height of its content under the chrome of its own window:
/// a panel that keeps to the app window has the band over its title row, and a compact or a grip title row no rule.
#[trial]
fn a_float_is_as_tall_as_its_content_under_its_own_windows_chrome() {
    let sizes = sizes();
    let source = vec2(240.0, 60.0);
    let chrome = |library: PanelSpec, config: &DockConfig| {
        let mut workspace = workspace();
        let specs = [(EXPLORER, PanelSpec::new("Explorer")), (LIBRARY, library)];
        let space = space().with_window_chromes(&sizes, config, true, specs.iter().map(|(panel, spec)| (panel, spec)));
        let actions = {
            let scene = DockScene::new(workspace.layout(), &space, false, &allow).source(source);
            actions(&scene, DockCommands::FloatPanel, &LIBRARY).expect("Library floats")
        };
        workspace.apply_all(actions, false, allow).expect("the workspace takes the float");
        workspace.layout().floating.first().expect("Library's window").rect.height() - source.y
    };
    let (regular, grip) = (DockConfig::default(), DockConfig::default().floating_grip(true));
    let library = || PanelSpec::new("Library");
    let cases = [
        ("an OS window", chrome(library(), &regular), sizes.window_chrome(false)),
        ("in the app window", chrome(library().allow_native(false), &regular), sizes.window_chrome(true)),
        ("compact", chrome(library().compact_window(), &regular), sizes.window_chrome_ruled(false, false)),
        ("a grip title row", chrome(library(), &grip), sizes.window_chrome_ruled(false, false)),
    ];
    for (window, had, wanted) in cases {
        assert!((had - wanted).abs() < 0.01, "{window}: {had} above the content, not {wanted}");
    }
}

/// A panel that a window hides does not decide its chrome, unless the window hides every panel it holds.
#[trial]
fn a_hidden_panel_decides_no_chrome_beside_a_shown_one() {
    let sizes = sizes();
    let specs = [(EXPLORER, PanelSpec::new("Explorer")), (LIBRARY, PanelSpec::new("Library").compact_window())];
    let chrome = |hidden: &[usize]| {
        let space = space().with_window_chromes(&sizes, &DockConfig::default(), false, specs.iter().map(|(panel, spec)| (panel, spec)));
        space.with_hidden_panels(hidden.iter().copied()).chrome_of(&[EXPLORER, LIBRARY])
    };
    let (regular, compact) = (sizes.window_chrome(true), sizes.window_chrome_ruled(true, false));
    assert_ne!(regular, compact, "a compact title row has no rule");
    assert_eq!(chrome(&[]), regular, "Explorer asks for no compact window");
    assert_eq!(chrome(&[EXPLORER]), compact, "Library shows alone");
    assert_eq!(chrome(&[EXPLORER, LIBRARY]), regular, "neither shows, so both count");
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

/// The first body of a folded pair keeps its own divider. The pair's handle stays exposed with no travel.
#[trial]
fn a_folded_pair_keeps_the_dividers_inside_its_first_body_and_they_still_move() {
    use craft_ui::contract::Bind;

    let first = Node::split(Axis::Y, SplitSize::Ratio(0.5), Node::tabs(vec![0usize], 0), Node::tabs(vec![1usize], 0));
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), first, Node::tabs(vec![2usize], 0));
    let start = Layout::new(Some(root), Vec::new());
    let layout = Rc::new(RefCell::new(start.clone()));
    let rects = Rc::new(RefCell::new(Vec::<(usize, Rect)>::new()));
    let (bound, revision, seen) = (layout.clone(), Rc::new(Cell::new(0u128)), rects.clone());
    let mut fixture = Fixture::new(move |ui| {
        let limits = |_: &usize| SizeLimits::default();
        let mut layout = bound.borrow_mut();
        let before = layout.clone();
        SplitArea::new("Panels", Bind::bound(&mut *layout), FrameRules::new(&limits), revision.get())
            .fold_second(true, "Console")
            .show(ui, |_, body| *seen.borrow_mut() = body.group_frames::<usize>());
        if *layout != before {
            revision.set(revision.get() + 1);
        }
    });
    fixture.room(vec2(600.0, 300.0)).settle();
    let rect_of = |panel: usize| rects.borrow().iter().find(|(key, _)| *key == panel).map(|(_, rect)| *rect);
    let (top, bottom) = (rect_of(0).expect("the top pane is shown"), rect_of(1).expect("the bottom pane is shown"));
    assert!(bottom.top() >= top.bottom(), "the first body keeps its own split: {top:?} {bottom:?}");
    let inner = |fixture: &Fixture| {
        fixture
            .by_role(Role::SPLITTER)
            .into_iter()
            .find(|node| node.rect.width() > node.rect.height())
            .expect("the first body's own divider is exposed")
    };
    let pair = fixture.by_role(Role::SPLITTER).into_iter().find(|node| node.rect.height() > node.rect.width()).expect("the pair's handle stays");

    fixture.drag_at(pair.rect.center() + vec2(0.0, pair.rect.height() / 4.0), vec2(-100.0, 0.0)).settle();
    assert_eq!(*layout.borrow(), start, "the folded pair's handle has no travel");
    fixture.access(AccessActionKind::SetValue(f64::from(pair.center().x - pair.rect.width())), &pair).settle();
    assert_eq!(*layout.borrow(), start, "SetValue on the folded pair's handle leaves the layout unchanged");

    fixture.drag_at(inner(&fixture).rect.center(), vec2(0.0, 40.0)).settle();
    let dragged = layout.borrow().clone();
    assert_ne!(dragged, start, "a drag on the first body's divider moves it");
    assert!(rect_of(0).expect("the top pane is shown").height() > top.height(), "the drag grows the top pane");
    let second_kept = |layout: &Layout<usize>, from: &Layout<usize>| match (&layout.root, &from.root) {
        (Some(Node::Split { size, second, .. }), Some(Node::Split { size: was, second: had, .. })) => size == was && second == had,
        _ => false,
    };
    assert!(second_kept(&dragged, &start), "the edit stays inside the first body: {:?}", dragged.root);

    let handle = inner(&fixture);
    fixture.access(AccessActionKind::Focus, &handle);
    fixture.idle(2);
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    let keyed = layout.borrow().clone();
    assert_ne!(keyed, dragged, "the arrow keys move the first body's divider");
    assert!(second_kept(&keyed, &start), "the key edit stays inside the first body: {:?}", keyed.root);

    let handle = inner(&fixture);
    let number = divider_number(&fixture, &handle);
    let requested = number.value.expect("the divider has a position").midpoint(*number.range.start());
    let before = rect_of(0).expect("the top pane is shown").height();
    fixture.access(AccessActionKind::SetValue(requested), &handle).settle();
    assert!(rect_of(0).expect("the top pane is shown").height() < before, "SetValue shrinks the top pane");
    assert!(second_kept(&layout.borrow(), &start), "SetValue leaves the pair's outer split size and second body unchanged");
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

/// A busy host can deliver the last pointer movements and button-up together. The split ends
/// where the button went up, even if the pointer already travelled on to another part.
#[trial]
fn a_split_drag_uses_the_release_position_when_the_last_moves_share_its_frame() {
    use craft_ui::runtime::env::Direction;
    use craft_ui::testing::pointer;

    for (axis, direction, delta) in
        [(Axis::Y, Direction::Ltr, vec2(0.0, 84.0)), (Axis::X, Direction::Ltr, vec2(84.0, 0.0)), (Axis::X, Direction::Rtl, vec2(-84.0, 0.0))]
    {
        let size = Rc::new(Cell::new(SplitSize::Ratio(0.5)));
        let mut fixture = Fixture::new({
            let size = size.clone();
            move |ui| {
                let limits = |_: &usize| SizeLimits::default();
                let pair = SplitArea::pair("Pair", axis, (0, 1), size.get(), FrameRules::new(&limits), 0).show(ui, |_, _| ());
                for event in pair.output.pair_size() {
                    if let Some(next) = event.value() {
                        size.set(*next);
                    }
                }
            }
        });
        fixture.room(vec2(600.0, 500.0)).direction(direction).settle();
        let handle = |f: &Fixture| f.by_role(Role::SPLITTER).first().expect("the pair has a divider").center();
        let from = handle(&fixture);
        let start = size.get();
        fixture.frame(vec![pointer::moved(from)]).frame(vec![pointer::press(from)]).release_at(from + delta.normalized()).settle();
        assert_eq!(size.get(), start, "a click within slop cannot resize the panes");
        fixture.advance(1.0).frame(vec![pointer::moved(from)]).frame(vec![pointer::press(from)]);
        let middle = from + delta * 0.5;
        fixture.frame(vec![pointer::moved(middle)]).settle();
        assert!(handle(&fixture).distance(middle) <= 1.0, "a drag is in progress");
        let divider = *fixture.by_role(Role::SPLITTER).first().expect("the pair has a divider");
        let number = divider_number(&fixture, &divider);
        let requested = number.value.expect("the divider has a position").midpoint(*number.range.start());
        let held = handle(&fixture);
        fixture.access(AccessActionKind::SetValue(requested), &divider);
        assert!(handle(&fixture).distance(held) <= 1.0, "SetValue leaves the held drag's proposal unchanged");

        let to = from + delta;
        fixture.frame(vec![pointer::moved(from + delta * 0.75), pointer::moved(to), pointer::release(to), pointer::moved(to + delta)]).settle();
        let landed = handle(&fixture);
        assert!(landed.distance(to) <= 1.0, "{axis:?}: expected the release {to:?}, got {landed:?}");
    }
}

#[trial]
fn set_value_moves_a_pair_divider_within_its_range() {
    let size = Rc::new(Cell::new(SplitSize::FixedFirst(120.0)));
    let bound = Rc::clone(&size);
    let mut fixture = Fixture::new(move |ui| {
        let floor = Env::of(ui).tokens.size.control.md;
        let limits = |_: &usize| SizeLimits::at_least(vec2(floor, floor));
        let pair = SplitArea::pair("Pair", Axis::X, (0, 1), bound.get(), FrameRules::new(&limits), u128::from(floor.to_bits())).show(ui, |_, _| ());
        for event in pair.output.pair_size() {
            if let Some(next) = event.value() {
                bound.set(*next);
            }
        }
    });
    fixture.room(vec2(600.0, 200.0)).settle();
    let divider = *fixture.by_role(Role::SPLITTER).first().expect("the pair has a divider");
    let number = |fixture: &Fixture| divider_number(fixture, &divider);
    let position = |fixture: &Fixture| number(fixture).value.expect("the divider has a position");
    let start = position(&fixture);
    let end = *number(&fixture).range.end();
    let requested = start.midpoint(end);
    fixture.access(AccessActionKind::SetValue(requested), &divider).settle();
    let moved = position(&fixture);
    assert!(start < moved && moved < end, "the divider moves toward the requested position");
    let interior = size.get();
    fixture.access(AccessActionKind::SetValue(f64::NAN), &divider).settle();
    assert_eq!(size.get(), interior, "NaN leaves the split size unchanged");
    fixture.access(AccessActionKind::SetValue(end + (end - start)), &divider).settle();
    assert!((position(&fixture) - end).abs() < 0.5, "the divider stops at the end of its range");
}

#[trial]
fn a_dock_column_edge_with_an_inverted_range_refuses_set_value_and_arrow_keys() {
    let width = sizes().least;
    let proposed = Rc::new(Cell::new(None));
    let seen = proposed.clone();
    let mut fixture = Fixture::new(move |ui| {
        let column = Column::new(vec![Group::new(vec![EXPLORER], 0)]);
        let spec = |_: &usize| PanelSpec::new("Explorer").limits(SizeLimits::at_least(vec2(width * 2.0, 0.0)));
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(width, width * 4.0));
        let output =
            DockColumn::new("Panels", global("dock", "narrow column"), &column, &spec).within(rect).show_groups_at(ui, rect, |_, _, _, _| ());
        if output.width.is_some() {
            seen.set(output.width);
        }
    });
    fixture.room(vec2(width * 4.0, width * 4.0)).settle();
    let edge = *fixture.by_role(Role::SPLITTER).first().expect("the narrow column has an edge divider");
    let number = divider_number(&fixture, &edge);
    assert!(number.range.start() > number.range.end(), "the panel minimum exceeds the width available to the column");
    fixture.access(AccessActionKind::SetValue(number.range.start().midpoint(*number.range.end())), &edge);
    assert_eq!(proposed.get(), None, "SetValue proposes no width");
    assert_eq!(fixture.tree().focused_key(), edge.node, "the edge has focus before the arrow key");
    fixture.frame(vec![key_press(Key::ArrowRight, Modifiers::NONE)]);
    assert_eq!(proposed.get(), None, "the arrow key proposes no width");
}

#[trial]
fn a_dock_column_holding_sizes_hides_its_step_arrow() {
    use craft_ui::docking::ColumnArrow;

    let held = Rc::new(Cell::new(false));
    let hold = held.clone();
    let mut fixture = Fixture::new(move |ui| {
        let column = Column::new(vec![Group::new(vec![EXPLORER], 0)]);
        let spec = |_: &usize| PanelSpec::new("Explorer");
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(260.0, 360.0));
        DockColumn::new("Panels", global("dock", "stepped column"), &column, &spec)
            .arrow(ColumnArrow::Steps(1))
            .hold_sizes(hold.get())
            .show_groups_at(ui, rect, |_, _, _, _| ());
    });
    fixture.room(vec2(600.0, 400.0)).settle();
    assert!(fixture.by_label("Show in two columns").is_some());
    held.set(true);
    fixture.settle();
    assert!(fixture.by_label("Show in two columns").is_none());
}

#[trial]
fn set_value_reports_dock_column_group_heights_and_edge_width_to_the_host() {
    let sizes = sizes();
    let rect = Rect::from_min_size(Pos2::new(sizes.least, 0.0), vec2(sizes.column, sizes.column * 2.0));
    let room = Rect::from_min_size(Pos2::ZERO, vec2(rect.width() * 3.0, rect.height()));
    let reported = Rc::new(RefCell::new((Vec::new(), None)));
    let read_only = Rc::new(Cell::new(false));
    let (seen, locked) = (reported.clone(), read_only.clone());
    let mut fixture = Fixture::new(move |ui| {
        let column = Column::new(vec![Group::new(vec![EXPLORER], 0), Group::new(vec![LIBRARY], 0)]);
        let spec = |_: &usize| PanelSpec::new("Panel");
        let output = DockColumn::new("Panels", global("dock", "resizable column"), &column, &spec)
            .within(room)
            .read_only(locked.get())
            .show_groups_at(ui, rect, |_, _, _, _| ());
        let mut seen = seen.borrow_mut();
        seen.0.extend(output.resized);
        seen.1 = output.width.or(seen.1);
    });
    fixture.room(room.size()).settle();
    let dividers = fixture.by_role(Role::SPLITTER);
    let groups = dividers.iter().find(|node| node.rect.width() > node.rect.height()).expect("the groups have a divider");
    let edge = dividers.iter().find(|node| node.rect.height() > node.rect.width()).expect("the column has an edge divider");

    let number = divider_number(&fixture, groups);
    let requested = number.value.expect("the group divider has a position").midpoint(*number.range.end());
    fixture.access(AccessActionKind::SetValue(requested), groups);
    {
        let (heights, width) = reported.take();
        let [(EXPLORER, first), (LIBRARY, second)] = heights.as_slice() else { panic!("both group heights are reported: {heights:?}") };
        assert!(first > second, "moving the boundary down makes the first group taller than the second");
        assert_eq!(width, None, "the group divider leaves the width unchanged");
    }

    let number = divider_number(&fixture, edge);
    let requested = number.value.expect("the edge has a position").midpoint(*number.range.end());
    fixture.access(AccessActionKind::SetValue(requested), edge);
    let (heights, width) = reported.take();
    assert_eq!(width, Some(requested as f32 - rect.left()), "the host gets the width measured from the column's outer edge");
    assert!(heights.is_empty(), "the edge divider leaves the group heights unchanged");

    // While a group divider is dragged the column keeps its width, and takes a request again after the drag.
    fixture.settle();
    fixture.drag_hold_at(groups.center(), vec2(0.0, 40.0));
    let (dragged, _) = reported.take();
    assert!(!dragged.is_empty(), "the group divider is dragged");
    fixture.access(AccessActionKind::SetValue(requested), edge);
    assert_eq!(reported.borrow().1, None, "a request on the edge is dropped during the drag of a group divider");
    let release = pointer::release(groups.center() + vec2(0.0, 40.0));
    fixture.frame(vec![release, access_request_on(AccessActionKind::SetValue(requested), edge)]);
    assert_eq!(reported.borrow().1, None, "and in the frame that ends the drag");
    fixture.settle();
    reported.take();
    fixture.access(AccessActionKind::SetValue(requested), edge);
    assert!(reported.take().1.is_some(), "the edge takes a request after the drag");

    read_only.set(true);
    fixture.access(AccessActionKind::SetValue(requested), edge);
    assert_eq!(reported.borrow().1, None, "the column refuses a resize in the frame it becomes read-only");
}

#[trial]
fn set_value_reports_an_iconic_column_edge_width_to_the_host() {
    let sizes = sizes();
    let rect = Rect::from_min_size(Pos2::new(sizes.least, 0.0), vec2(sizes.iconic_least, sizes.column * 2.0));
    let room = Rect::from_min_size(Pos2::ZERO, vec2(sizes.column * 3.0, rect.height()));
    let proposed = Rc::new(Cell::new(None));
    let seen = proposed.clone();
    let mut fixture = Fixture::new(move |ui| {
        let column = Column::new(vec![Group::new(vec![EXPLORER], 0)]).with_iconic(true);
        let spec = |_: &usize| PanelSpec::new("Explorer");
        let output = IconicColumn::new("Panels", global("dock", "iconic column"), &column, Bind::kept(), &spec).within(room).show_flyouts_at(
            ui,
            rect,
            |_, _, _, _| None,
        );
        if output.width.is_some() {
            seen.set(output.width);
        }
    });
    fixture.room(room.size()).settle();
    let edge = *fixture.by_role(Role::SPLITTER).first().expect("the iconic column has an edge divider");
    let number = divider_number(&fixture, &edge);
    let requested = number.value.expect("the edge has a position").midpoint(*number.range.end());
    fixture.access(AccessActionKind::SetValue(requested), &edge);
    assert_eq!(proposed.get(), Some(requested as f32 - rect.left()), "the host gets the iconic width measured from the column's outer edge");
}

#[trial]
fn set_value_reports_stack_section_body_heights_to_the_host() {
    let resized = Rc::new(RefCell::new(Vec::new()));
    let seen = resized.clone();
    let mut fixture = Fixture::new(move |ui| {
        let sections = vec![StackSection::new(true), StackSection::new(true)];
        seen.borrow_mut().extend(StackSections::new(sections).label("Sections").show(ui, |_, _| ()).output.resized);
    });
    fixture.room(vec2(240.0, 300.0)).settle();
    let divider = *fixture.by_role(Role::SPLITTER).first().expect("the open sections have a divider");
    let number = divider_number(&fixture, &divider);
    let start = number.value.expect("the divider has a position");
    let (lo, hi) = (*number.range.start(), *number.range.end());
    let requested = start.midpoint(hi);
    fixture.access(AccessActionKind::SetValue(requested), &divider);
    let resized = resized.borrow();
    let [(0, first), (1, second)] = resized.as_slice() else { panic!("both section body heights are reported: {resized:?}") };
    let available = (hi - lo) as f32;
    assert!((first + second - available).abs() <= f32::EPSILON * available, "the two bodies keep the space available to them");
    assert!(first > second, "moving the boundary down makes the first body taller than the second");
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

/// A divider whose sizes start to be held in the pass of a double click's second press asks for no reset: the press
/// still reaches the divider that the pass before declared.
#[trial]
fn a_double_click_as_the_sizes_start_to_be_held_asks_for_no_reset() {
    for holds in [false, true] {
        let held = Rc::new(Cell::new(false));
        let resets = Rc::new(RefCell::new(Vec::<Vec<bool>>::new()));
        let mut fixture = Fixture::new({
            let (held, resets) = (held.clone(), resets.clone());
            move |ui| {
                let limits = |_: &usize| SizeLimits::at_least(vec2(40.0, 40.0));
                let area = SplitArea::pair("Pair", Axis::X, (0, 1), SplitSize::FixedFirst(200.0), FrameRules::new(&limits), 0);
                let area = area.hold_sizes(held.get()).show(ui, |_, _| ());
                resets.borrow_mut().extend(area.output.reset);
            }
        });
        fixture.room(vec2(600.0, 200.0)).settle();
        let at = fixture.by_role(Role::SPLITTER).first().expect("the divider is exposed").center();
        fixture.click_at(at);
        assert!(resets.borrow().is_empty(), "one click asks for no reset");
        held.set(holds);
        fixture.frame(vec![pointer::press(at)]);
        fixture.frame(vec![pointer::release(at)]).settle();
        let expected = if holds { Vec::new() } else { vec![Vec::<bool>::new()] };
        assert_eq!(*resets.borrow(), expected, "only a pair that gives up its sizes resets, holds={holds}");
    }
}

/// A click on a button that the divider takes the place of is not the first click of a double click on the divider: the
/// next press there asks for no reset, and the one after it does.
#[trial]
fn a_press_on_a_divider_that_follows_a_click_on_a_button_asks_for_no_reset() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    let split = Rc::new(Cell::new(true));
    let resets = Rc::new(Cell::new(0_usize));
    let mut fixture = Fixture::new({
        let (split, resets) = (split.clone(), resets.clone());
        move |ui| {
            if !split.get() {
                let room = ui.max_rect();
                Button::new("Split").show_at(ui, room);
                return;
            }
            let limits = |_: &usize| SizeLimits::at_least(vec2(40.0, 40.0));
            let area = SplitArea::pair("Pair", Axis::X, (0, 1), SplitSize::FixedFirst(200.0), FrameRules::new(&limits), 0).show(ui, |_, _| ());
            resets.set(resets.get() + usize::from(area.output.reset.is_some()));
        }
    });
    fixture.room(vec2(600.0, 200.0)).settle();
    let at = fixture.by_role(Role::SPLITTER).first().expect("the divider is exposed").center();
    split.set(false);
    fixture.settle();
    assert!(fixture.by_label("Split").expect("the button shows").rect.contains(at), "the button covers the divider's place");
    fixture.click_at(at);
    split.set(true);
    fixture.idle(2);
    fixture.click_at(at);
    assert_eq!(resets.get(), 0, "one press on the divider");
    fixture.click_at(at);
    assert_eq!(resets.get(), 1, "two presses on the divider");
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

/// A stacked rail with invalid heights keeps the minimum and maximum of an ordinary group.
#[trial]
fn a_stacked_rail_with_invalid_heights_keeps_its_panel_limits() {
    let sizes = sizes();
    let room = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 300.0));
    let limits = |panel: &usize| {
        if *panel == EXPLORER { SizeLimits::new(vec2(80.0, 60.0), vec2(600.0, 100.0)) } else { SizeLimits::at_least(vec2(80.0, 20.0)) }
    };
    let base = FrameRules::new(&limits);
    for wanted in [0.0, 240.0] {
        let root = Node::split(Axis::Y, SplitSize::FixedFirst(wanted), Node::tabs(vec![EXPLORER], 0), Node::tabs(vec![LIBRARY], 0));
        let shown = |rules: &FrameRules<'_, usize>| frames(&root, room, &sizes, rules, false).groups[0].rect;
        let ordinary = shown(&base);
        for pair in [[f32::NAN, 70.0], [0.0, f32::INFINITY], [-1.0, 70.0], [0.0, SizeLimits::BOUND + 1.0], [50.0, 40.0]] {
            let heights = |panel: &usize| (*panel == EXPLORER).then_some(pair);
            assert_eq!(shown(&base.rail_heights(&heights)), ordinary, "{pair:?} leaves the group at its ordinary size when it asks for {wanted}");
        }
    }
}

#[trial]
fn transient_dock_width_keeps_the_canvas_and_its_split_in_place() {
    let sizes = with_cx(&egui::Context::default(), &tokens(Mode::Light, Contrast::Standard), Variant::SECONDARY, ControlSize::Md, DockSizes::style);
    let room = Rect::from_min_size(Pos2::new(30.0, 15.0), vec2(660.0, 300.0));
    let limits = |_: &usize| SizeLimits::at_least(vec2(80.0, 20.0));
    let base = FrameRules::new(&limits).dock_gap(9.0);
    let canvas = Node::split(Axis::Y, SplitSize::Ratio(0.4), Node::tabs(vec![EXPLORER], 0), Node::tabs(vec![LIBRARY], 0));

    for side in [DockEdge::Start, DockEdge::End] {
        let with_dock = |width| {
            let dock = Node::dock(side, vec![Column::new(vec![Group::new(vec![3], 0)]).with_width(width)]);
            let canvas = canvas.clone();
            let (first, second) = if side == DockEdge::Start { (dock, canvas) } else { (canvas, dock) };
            Node::split(Axis::X, SplitSize::Ratio(0.5), first, second)
        };
        let wide = with_dock(175.0);
        let rail = with_dock(45.0);
        let wide_width = |_: &[Column<usize>]| 175.0;
        let rail_width = |_: &[Column<usize>]| 45.0;

        for rtl in [false, true] {
            let regular = frames(&wide, room, &sizes, &base.dock_width(&wide_width), rtl);
            let rail = frames(&rail, room, &sizes, &base.dock_width(&rail_width), rtl);
            let hidden = frames(&canvas, room, &sizes, &base, rtl);
            let canvas_frames = |list: &craft_ui::docking::tree::Frames<'_, usize>| {
                list.groups.iter().filter(|group| !group.is_dock()).map(|group| group.rect).collect::<Vec<_>>()
            };
            assert_ne!(canvas_frames(&regular), canvas_frames(&hidden), "the ordinary dock reserves space");

            for (claimed, expected) in [(0.0, &hidden), (45.0, &rail)] {
                let claim = |edge| (edge == side).then_some(claimed);
                let rules = base.dock_width(&wide_width).dock_claim_width(&claim);
                let shown = frames(&wide, room, &sizes, &rules, rtl);
                assert_eq!(canvas_frames(&shown), canvas_frames(expected), "{side:?} RTL {rtl} claim {claimed}");
                assert_eq!(shown.handles[0].divider, expected.handles[0].divider);
                let dock = shown.groups.iter().find(|group| group.is_dock()).expect("the dock is drawn");
                let ordinary = regular.groups.iter().find(|group| group.is_dock()).expect("the ordinary dock is drawn");
                assert_eq!(dock.rect, ordinary.rect, "the revealed dock keeps its actual width and edge");
                assert!(dock.rect.intersects(canvas_frames(&shown)[0]), "the revealed dock overlaps the canvas");
            }
        }
    }
}

/// A dock that keeps a rail narrower than a pane: the sibling beside the revealed dock's subtree keeps the place it has
/// at rest, as the resting rail reserves at least a pane.
#[trial]
fn a_claim_narrower_than_a_pane_keeps_the_resting_layout_of_its_neighbours() {
    let sizes = with_cx(&egui::Context::default(), &tokens(Mode::Light, Contrast::Standard), Variant::SECONDARY, ControlSize::Md, DockSizes::style);
    let rail = (sizes.least_pane - 5.0).max(1.0);
    assert!(rail < sizes.least_pane, "the rail is narrower than a pane");
    let room = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 300.0));
    let limits = |_: &usize| SizeLimits::at_least(vec2(80.0, 20.0));
    let base = FrameRules::new(&limits).dock_gap(9.0);
    // The start dock asks for nearly the whole room, so the canvas and the end dock get only their minimum.
    let layout = |end: f32| {
        let start = Node::dock(DockEdge::Start, vec![Column::new(vec![Group::new(vec![LIBRARY], 0)]).with_width(500.0)]);
        let end = Node::dock(DockEdge::End, vec![Column::new(vec![Group::new(vec![3], 0)]).with_width(end)]);
        Node::split(Axis::X, SplitSize::Ratio(0.8), start, Node::split(Axis::X, SplitSize::Ratio(0.8), Node::tabs(vec![EXPLORER], 0), end))
    };
    let canvas_frames = |list: &craft_ui::docking::tree::Frames<'_, usize>| {
        list.groups.iter().filter(|group| !group.is_dock()).map(|group| group.rect).collect::<Vec<_>>()
    };
    let (rail_layout, wide_layout) = (layout(rail), layout(175.0));
    let resting = frames(&rail_layout, room, &sizes, &base, false);
    let claim = |edge| (edge == DockEdge::End).then_some(rail);
    let rules = base.dock_claim_width(&claim);
    let revealed = frames(&wide_layout, room, &sizes, &rules, false);
    assert_eq!(canvas_frames(&revealed), canvas_frames(&resting), "the canvas keeps its resting rect while the end dock is revealed");
}

/// A revealed dock that keeps no width lifts no maximum: a capped sibling in its split keeps the width it has while
/// the dock is hidden.
#[trial]
fn a_zero_claim_keeps_the_maximum_of_the_panel_beside_it() {
    let sizes = with_cx(&egui::Context::default(), &tokens(Mode::Light, Contrast::Standard), Variant::SECONDARY, ControlSize::Md, DockSizes::style);
    let room = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 300.0));
    let limits = |panel: &usize| {
        if *panel == LIBRARY { SizeLimits::new(vec2(80.0, 20.0), vec2(100.0, SizeLimits::BOUND)) } else { SizeLimits::at_least(vec2(80.0, 20.0)) }
    };
    let base = FrameRules::new(&limits).dock_gap(10.0);
    let capped = || Node::tabs(vec![LIBRARY], 0);
    let hidden = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![EXPLORER], 0), capped());
    let end = Node::dock(DockEdge::End, vec![Column::new(vec![Group::new(vec![3], 0)]).with_width(175.0)]);
    let revealed =
        Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![EXPLORER], 0), Node::split(Axis::X, SplitSize::Ratio(0.5), capped(), end));
    let canvas_frames = |list: &craft_ui::docking::tree::Frames<'_, usize>| {
        list.groups.iter().filter(|group| !group.is_dock()).map(|group| group.rect).collect::<Vec<_>>()
    };
    let at_rest = frames(&hidden, room, &sizes, &base, false);
    let claim = |edge| (edge == DockEdge::End).then_some(0.0);
    let shown = frames(&revealed, room, &sizes, &base.dock_claim_width(&claim), false);
    assert_eq!(canvas_frames(&shown), canvas_frames(&at_rest), "the capped panel keeps its rest width while the end dock is revealed");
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

/// The steps of a floated group are read off its window's width by the grid of the first panel shown, and of its first
/// panel while none is.
#[trial]
fn a_floated_toolbar_group_takes_the_steps_of_its_first_shown_panels_grid() {
    let grid = |panel: &usize| if *panel == EXPLORER { DockGrid::new(100.0, 90.0, 14) } else { DockGrid::new(40.0, 32.0, 14) };
    let spec = |panel: &usize| PanelSpec::new("Tools").grid(grid(panel));
    let group = vec![EXPLORER, LIBRARY];
    let docked = Layout::new(Some(Node::tabs(group.clone(), 0)), Vec::new());
    let steps = |width: f32, shown: &dyn Fn(&usize) -> bool| {
        let window = Floating::single(1, group.clone(), 0, Rect::from_min_size(Pos2::ZERO, vec2(width, 300.0)));
        sizes().missing_steps(&docked, &Layout::new(None, vec![window]), &EXPLORER, &spec, shown)
    };
    let given = |steps| Some(Action::set_column_steps(EXPLORER, steps));
    let library = grid(&LIBRARY).width(2);
    assert_eq!(steps(library, &|panel| *panel == LIBRARY), given(2), "Library's grid, where Explorer is hidden");
    assert_eq!(steps(library, &|_| true), given(1), "no step of Explorer's grid is that wide");
    assert_eq!(steps(grid(&EXPLORER).width(2), &|_| false), given(2), "Explorer's grid, where neither is shown");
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

/// Hide Tabs is a toggle: its state is checked while the strip is hidden, and running it again shows the strip, so a
/// shortcut brings the tabs back. An accordion section and a panel shown in a flyout have no strip to hide.
#[trial]
fn hide_tabs_toggles_and_is_off_where_no_strip_hides() {
    let state = |workspace: &Workspace<usize>| {
        let space = space();
        let states = dock_states(&DockScene::new(workspace.layout(), &space, false, &allow), &LIBRARY);
        let state = states.iter().find(|(command, _)| *command == DockCommands::HideTabs).map(|(_, state)| state.clone());
        state.map(|state| (state.is_enabled(), state.is_checked())).expect("Hide Tabs has a state")
    };
    let mut workspace = workspace();
    assert_eq!(state(&workspace), (true, Some(false)), "the strip shows");
    run(&mut workspace, DockCommands::HideTabs);
    assert_eq!(state(&workspace), (true, Some(true)), "the command hides it");
    run(&mut workspace, DockCommands::HideTabs);
    assert_eq!(state(&workspace), (true, Some(false)), "the command shows it again");
    let room = space();
    let scene = DockScene::new(workspace.layout(), &room, false, &allow);
    assert!(matches!(actions(&scene, DockCommands::HideTabs, &0), Err(DockError::MissingPanel)), "the absent panel is refused");

    let mut icons = Column::new(vec![Group::new(vec![LIBRARY], 0)]);
    icons.iconic = true;
    let accordion = Node::stack(vec![craft_behavior::dock::StackEntry::new(LIBRARY)]);
    for root in [accordion, Node::dock(DockEdge::End, vec![icons])] {
        let workspace = Workspace::new(Layout::new(Some(root), Vec::new()));
        assert!(!state(&workspace).0, "no strip hides: {:?}", workspace.layout());
        let space = space();
        let scene = DockScene::new(workspace.layout(), &space, false, &allow);
        assert!(matches!(actions(&scene, DockCommands::HideTabs, &LIBRARY), Err(DockError::InvalidPlacement)), "the placement is refused");
    }
}

/// Title rows six points taller, padding included.
static TALL_TITLES: Adjust<TitleRowStyle> = Adjust::new("test.tall-titles", |style, _| {
    style.metrics.min_size.y += 4.0;
    style.metrics.padding.top += 2.0;
});

/// The dock sizes a floating window before it shows its title row, so the height it adds for the row follows an
/// adjustment of the row's style.
#[trial]
fn a_floating_windows_chrome_follows_an_adjusted_title_row() {
    let seen = Rc::new(Cell::new((0.0, 0.0)));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let plain = DockSizes::of_scope(ui).window_chrome(true);
        let mut tall = plain;
        with_env(ui, |scope| _ = scope.adjust(&TALL_TITLES), |ui| tall = DockSizes::of_scope(ui).window_chrome(true));
        out.set((plain, tall));
    });
    fixture.settle();
    let (plain, tall) = seen.get();
    assert!((tall - plain - 6.0).abs() < 0.01, "{tall} against {plain}");
}

/// Containers whose title row has a rule with nothing round it, and with room and a width that are not finite.
static NO_ROOM: Adjust<ContainerStyle> = Adjust::new("test.no-room", |style, _| {
    style.header_rule = true;
    (style.header_lead, style.header_gap) = (Some(0.0), Some(0.0));
});
static ENDLESS_ROOM: Adjust<ContainerStyle> = Adjust::new("test.endless-room", |style, _| {
    style.header_rule = true;
    (style.header_lead, style.header_gap) = (Some(f32::INFINITY), Some(f32::INFINITY));
});
static ENDLESS_RULE: Adjust<ContainerStyle> = Adjust::new("test.endless-rule", |style, _| {
    style.header_rule = true;
    style.rule = Some(RuleLook { color: egui::Color32::RED, width: RuleWidth::Points(f32::INFINITY) });
    style.header_lead = Some(8.0);
});

/// A room or a rule width that is not finite counts as none in the height a dock keeps above a body, docked or
/// floating, so a window and its drop place keep a size.
#[trial]
fn endless_room_in_a_containers_look_counts_as_none() {
    let seen = Rc::new(Cell::new([(0.0, 0.0); 3]));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut all = [(0.0, 0.0); 3];
        for (at, look) in all.iter_mut().zip([&NO_ROOM, &ENDLESS_ROOM, &ENDLESS_RULE]) {
            with_env(
                ui,
                |scope| _ = scope.adjust(look),
                |ui| {
                    let sizes = DockSizes::of_scope(ui);
                    *at = (sizes.window_chrome(true), sizes.open_strip());
                },
            );
        }
        out.set(all);
    });
    fixture.settle();
    let [none, room, rule] = seen.get();
    assert_eq!(room, none, "endless room round the rule");
    assert!(rule.0.is_finite() && rule.0 <= none.0, "an endless rule: {} against {}", rule.0, none.0);
}

/// The dock keeps one text row for a window's title also where an app builds the row's style itself: only an adjustment
/// changes that.
#[trial]
fn a_replaced_title_row_leaves_a_windows_chrome_alone() {
    let heights = |looks: Looks| {
        let ctx = egui::Context::default();
        craft_ui::install(&ctx, InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::default())).looks(looks)).unwrap();
        let mut seen = [0.0; 3];
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let sizes = DockSizes::of_scope(ui);
            (seen[0], seen[1]) = (sizes.title_row, sizes.titled_row);
            with_env(ui, |scope| _ = scope.adjust(&TALL_TITLES), |ui| seen[2] = DockSizes::of_scope(ui).title_row);
        });
        output.textures_delta.clear();
        seen
    };
    let mut looks = Looks::new();
    looks.style::<TitleRow<'static>>(|cx, key| {
        let mut style = <TitleRow<'_> as Component>::style(cx, key);
        style.metrics.min_size.y += 10.0;
        style.text.role = TypeRole::Heading;
        style
    });
    let (shared, replaced) = (heights(Looks::new()), heights(looks));
    assert_eq!(replaced[..2], shared[..2]);
    assert!(replaced[2] > replaced[0], "an adjustment still makes the row higher: {replaced:?}");
}

static TALL_NAMES: Adjust<TitleRowStyle> = Adjust::new("test.tall-names", |style, _| {
    if style.text.role == TypeRole::BodyStrong {
        style.metrics.min_size.y += 12.0;
    }
});

/// The title row of a floating window is a heading with the window's name, and its menu button starts with that name, also
/// where the row paints no title because the tabs below name the panels.
#[trial]
fn a_floating_windows_title_row_has_the_windows_name() {
    for titled in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            let rect = Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(200.0, 200.0));
            let group = FloatingGroup::new("Layers", rect).actions(vec![HeaderAction::Menu]);
            let group = if titled { group.titled() } else { group };
            let _ = group.show_group(ui, |_, _| {});
        });
        fixture.room(vec2(400.0, 400.0)).settle();
        let tree = fixture.tree();
        let names = |role| fixture.by_role(role).iter().map(|target| tree.name_of(target.node).map(str::to_owned)).collect::<Vec<_>>();
        assert_eq!(names(Role::HEADING), [Some("Layers".to_owned())], "titled: {titled}");
        assert!(names(Role::BUTTON).contains(&Some("Layers menu".to_owned())), "titled: {titled}: {:?}", names(Role::BUTTON));
    }
}

/// A window that names itself keeps the room of its own title row, whose role a plain bar's isn't: its fitted content
/// shows whole when an app makes that row higher.
#[trial]
fn a_titled_windows_fitted_content_shows_whole_under_a_taller_title() {
    let seen = Rc::new(Cell::new(0.0));
    let out = seen.clone();
    let size = vec2(200.0, 160.0);
    let mut fixture = Fixture::new(move |ui| {
        let rect = Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(200.0, 200.0));
        let group = FloatingGroup::new("Layers", rect).titled().column(WindowColumn::fitted(DockEdge::End, size));
        with_env(ui, |scope| _ = scope.adjust(&TALL_NAMES), |ui| _ = group.show_group(ui, |ui, _| out.set(ui.max_rect().height())));
    });
    fixture.room(vec2(400.0, 400.0)).settle();
    assert!((seen.get() - size.y).abs() < 0.5, "the content has {}", seen.get());
}

static PADDED_FOLD: Adjust<DisclosureStyle> = Adjust::new("test.padded-fold", |style, _| {
    style.metrics.padding.start += 3.0;
    style.metrics.padding.end += 5.0;
});

/// The handle of a pair that folds is as thick as its fold button, so it grows by the padding an app gives the button.
#[trial]
fn a_pairs_fold_handle_is_as_thick_as_the_padded_fold_button() {
    let thickness = |change: fn(&mut Overrides)| {
        let rects = Rc::new(RefCell::new(Vec::<(usize, Rect)>::new()));
        let seen = rects.clone();
        let mut fixture = Fixture::new(move |ui| {
            let limits = |_: &usize| SizeLimits::default();
            let pair = SplitArea::pair("Pair", Axis::X, (0, 1), SplitSize::Ratio(0.5), FrameRules::new(&limits), 0).fold_second(false, "Console");
            with_env(ui, change, |ui| pair.show(ui, |_, body| *seen.borrow_mut() = body.group_frames::<usize>()));
        });
        fixture.room(vec2(600.0, 200.0)).settle();
        let rects = rects.borrow();
        let rect_of = |panel: usize| rects.iter().find(|(key, _)| *key == panel).map(|(_, rect)| *rect).expect("the pane is shown");
        rect_of(1).left() - rect_of(0).right()
    };
    let (plain, padded) = (thickness(|_| {}), thickness(|scope| _ = scope.adjust(&PADDED_FOLD)));
    assert!((padded - plain - 8.0).abs() < 0.01, "{padded} against {plain}");
}
