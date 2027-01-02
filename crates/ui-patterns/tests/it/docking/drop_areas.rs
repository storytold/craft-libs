//! Where a dock takes a drop: the zones of a group's body, the tab rows and bars, the edges of columns, and what happens
//! where nothing takes it. Every trial drags with the pointer and reads the layout the release leaves.

use super::drop_preview::{Bed, Canvas, bed_in, hold_at, tab};
use craft_behavior::dock::{Action, Column, DockEdge, Floating, Group, Layout, Node, PanelPlace, Permissions, SplitSize, Workspace, node_at};
use craft_behavior::{Axis, DockSide};
use craft_ui::contract::{PlainData, Role};
use craft_ui::docking::{DockConfig, DockSizes, PanelSpec, PanelSpecs};
use craft_ui::runtime::drag;
use craft_ui::runtime::env::Direction;
use craft_ui::testing::pointer::{moved, release, wheel};
use craft_ui::testing::trial;
use egui::{Key, Modifiers, Pos2, Rect, Vec2};
use std::sync::Arc;

pub(super) const ROOM: Vec2 = Vec2::new(1000.0, 700.0);
/// The canvas.
pub(super) const PAGE: usize = 1;
/// The panels of the window a drag starts from.
pub(super) const DRAGGED: usize = 7;
pub(super) const REST: usize = 8;
/// Panels that take no others.
const ALONE: usize = 60;
const SOURCE_AT: Rect = Rect { min: Pos2::new(20.0, 60.0), max: Pos2::new(220.0, 240.0) };
const OTHER_AT: Rect = Rect { min: Pos2::new(300.0, 60.0), max: Pos2::new(520.0, 320.0) };

/// What is dragged out of the source window.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Unit {
    Panel,
    Group,
    Window,
}

const UNITS: [Unit; 3] = [Unit::Panel, Unit::Group, Unit::Window];

/// What a release did with the dragged panel, against the panel the pointer aimed at.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Landed {
    /// The layout is as before.
    Stays,
    /// It is in a window without the other panel.
    Floats,
    Joins,
    /// It has a group, a column or a frame of its own on that side of the other panel's.
    Beside(DockSide),
    Elsewhere,
}

use Landed::{Beside, Floats, Joins, Stays};

/// The panels by number: [`PAGE`] is the canvas and [`ALONE`] takes no other panel.
#[derive(PlainData)]
struct Specs;

impl PanelSpecs<usize> for Specs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        Canvas { canvases: &[PAGE], splits: false }.spec(panel)
    }

    fn permissions(&self, panel: &usize) -> Permissions {
        match *panel {
            PAGE => Permissions::PROTECTED,
            ALONE => Permissions::ALL.accepts_tabs(false).accepts_splits(false).shares_column(false),
            _ => Permissions::ALL,
        }
    }
}

pub(super) fn column(groups: &[usize]) -> Column<usize> {
    Column::new(groups.iter().map(|panel| Group::new(vec![*panel], 0)).collect()).with_width(200.0)
}

/// `root` under the window a drag starts from and `others`.
fn bed(root: Node<usize>, others: Vec<Floating<usize>>, config: DockConfig) -> Bed {
    bed_from(SOURCE_AT, root, others, config)
}

/// [`bed`] with the window a drag starts from at `source`.
fn bed_from(source: Rect, root: Node<usize>, others: Vec<Floating<usize>>, config: DockConfig) -> Bed {
    let mut floating = vec![Floating::single(100, vec![DRAGGED, REST], 0, source)];
    floating.extend(others);
    bed_in(ROOM, Layout::new(Some(root), floating), Specs, config)
}

/// The canvas beside an end dock of `columns`, the one at the window edge first.
pub(super) fn docked(columns: Vec<Column<usize>>) -> Node<usize> {
    let width = 205.0 * columns.len() as f32;
    Node::split(Axis::X, SplitSize::FixedSecond(width), Node::tabs(vec![PAGE], 0), Node::dock(DockEdge::End, columns))
}

pub(super) fn sizes(bed: &Bed) -> DockSizes {
    DockSizes::of(bed.fixture.ctx())
}

/// The rect of the group of `panel` alone, tab row and body, as the area first showed it.
pub(super) fn shown(bed: &Bed, panel: usize) -> Rect {
    *bed.shown.borrow().get(&vec![panel]).unwrap_or_else(|| panic!("the group of {panel} shows"))
}

/// The rect of the button that stands for `panel` in a collapsed column.
pub(super) fn icon(bed: &Bed, panel: usize) -> Rect {
    let (tree, name) = (bed.fixture.tree(), format!("Panel {panel}"));
    let found = bed.fixture.by_role(Role::BUTTON).into_iter().find(|node| craft_ui::testing::access::name(tree, node.node) == Some(&name));
    found.unwrap_or_else(|| panic!("the icon of {panel} shows")).rect
}

fn landed(before: &Layout<usize>, after: &Layout<usize>, target: usize) -> Landed {
    if before == after {
        return Stays;
    }
    let (Some(at), Some(of)) = (after.place(&DRAGGED), after.place(&target)) else { return Landed::Elsewhere };
    let beside = |axis: Axis, first: bool| {
        let (before, after) = if axis == Axis::X { (DockSide::Start, DockSide::End) } else { (DockSide::Top, DockSide::Bottom) };
        Beside(if first { before } else { after })
    };
    match (&at, &of) {
        _ if at == of => Joins,
        (PanelPlace::Floating { window, group, .. }, PanelPlace::Floating { window: other, group: below, .. }) if window == other => {
            beside(Axis::Y, group < below)
        }
        (PanelPlace::Floating { .. }, _) => Floats,
        (PanelPlace::Dock { path, column, group, .. }, PanelPlace::Dock { path: other, column: beside_column, group: below, .. })
            if path == other =>
        {
            if column == beside_column {
                return beside(Axis::Y, group < below);
            }
            // The columns of a dock are listed from the window edge inwards.
            let at_end = matches!(node_at(after.root.as_ref().expect("a docked tree"), path), Some(Node::Dock { side: DockEdge::End, .. }));
            beside(Axis::X, (column < beside_column) != at_end)
        }
        (PanelPlace::Node(path), PanelPlace::Node(other)) if path.len() == other.len() && path[..path.len() - 1] == other[..other.len() - 1] => {
            match node_at(after.root.as_ref().expect("a docked tree"), &path[..path.len() - 1]) {
                Some(Node::Split { axis, .. }) => beside(*axis, !path[path.len() - 1]),
                _ => Landed::Elsewhere,
            }
        }
        _ => Landed::Elsewhere,
    }
}

/// Where a press starts a drag of `unit` out of the source window.
fn handle(bed: &Bed, unit: Unit) -> Pos2 {
    match unit {
        Unit::Panel => tab(bed, DRAGGED).center(),
        Unit::Group => {
            let last = tab(bed, REST);
            Pos2::new(last.right() + 8.0, last.center().y)
        }
        Unit::Window => bed.workspace.borrow().layout().floating[0].rect.min + Vec2::new(40.0, 12.0),
    }
}

/// Drags `unit` along `path`, the first point in one sweep, lets go at the last and tells what that did. The layout goes back
/// to the one before.
fn drop_along(bed: &mut Bed, unit: Unit, path: &[Pos2], target: usize) -> Landed {
    let before = bed.workspace.borrow().layout().clone();
    let from = handle(bed, unit);
    hold_at(bed, from, path[0]);
    for at in path {
        bed.fixture.frame(vec![moved(*at)]).idle(1);
    }
    bed.fixture.frame(vec![release(path[path.len() - 1])]).settle();
    let after = bed.workspace.borrow().layout().clone();
    *bed.workspace.borrow_mut() = Arc::new(Workspace::new(before.clone()));
    bed.fixture.settle();
    landed(&before, &after, target)
}

/// Drops each unit at every place and compares what it did with what the table says.
fn check(bed: &mut Bed, units: &[Unit], places: &[(&str, Pos2, usize, Landed)]) {
    let mut wrong = Vec::new();
    for unit in units {
        for (place, at, target, expected) in places {
            let did = drop_along(bed, *unit, &[*at], *target);
            if did != *expected {
                wrong.push(format!("{unit:?} at {place} ({at:?}): {did:?}, not {expected:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Drops the panel at every place, and the group and the window at every other one each.
fn check_all(bed: &mut Bed, places: &[(&str, Pos2, usize, Landed)]) {
    check(bed, &[Unit::Panel], places);
    for (at, place) in places.iter().enumerate() {
        check(bed, &[if at % 2 == 0 { Unit::Group } else { Unit::Window }], std::slice::from_ref(place));
    }
}

/// The body of a docked group joins but for a band at the start and end, for a new column, and one at the bottom, for a
/// group below. The tab row under a seam and what lies right under the tabs join too.
#[trial]
fn the_body_of_a_docked_group_joins_but_for_bands_at_its_sides_and_its_bottom() {
    let mut bed = bed(docked(vec![column(&[20, 30]), column(&[40])]), Vec::new(), DockConfig::default());
    let (group, below, strip) = (shown(&bed, 20), shown(&bed, 30), sizes(&bed).strip);
    let (x, y) = (group.center().x, group.center().y);
    let places = [
        ("the tab row", Pos2::new(x, group.top() + strip * 0.5), 20, Joins),
        ("under the tabs", Pos2::new(x, group.top() + strip + 3.0), 20, Joins),
        ("the middle", Pos2::new(x, y), 20, Joins),
        ("the start band", Pos2::new(group.left() + 18.0, y), 20, Beside(DockSide::Start)),
        ("past the start band", Pos2::new(group.left() + 30.0, y), 20, Joins),
        ("the end band", Pos2::new(group.right() - 18.0, y), 20, Beside(DockSide::End)),
        ("before the end band", Pos2::new(group.right() - 30.0, y), 20, Joins),
        ("the bottom band", Pos2::new(x, group.bottom() - 18.0), 20, Beside(DockSide::Bottom)),
        ("above the bottom band", Pos2::new(x, group.bottom() - 32.0), 20, Joins),
        ("the seam", Pos2::new(x, below.top() - 6.0), 30, Beside(DockSide::Top)),
        ("the top of the lower tab row", Pos2::new(x, below.top() + 1.0), 30, Joins),
        ("the column bar", Pos2::new(x, sizes(&bed).bar * 0.5), 20, Beside(DockSide::Top)),
    ];
    check_all(&mut bed, &places);
}

/// A floating window is one column: its sides join, and only its bottom and its title row take a group.
#[trial]
fn a_floating_window_joins_at_its_sides_and_takes_a_group_at_its_bottom_and_its_title_row() {
    let other = Floating::single(101, vec![50], 0, OTHER_AT);
    let mut bed = bed(docked(vec![column(&[20])]), vec![other], DockConfig::default());
    let (group, strip) = (shown(&bed, 50), sizes(&bed).strip);
    let (x, y) = (group.center().x, group.center().y);
    let places = [
        ("the start side", Pos2::new(group.left() + 6.0, y), 50, Joins),
        ("the end side", Pos2::new(group.right() - 6.0, y), 50, Joins),
        ("under the tabs", Pos2::new(x, group.top() + strip + 3.0), 50, Joins),
        ("the bottom band", Pos2::new(x, group.bottom() - 18.0), 50, Beside(DockSide::Bottom)),
        ("above the bottom band", Pos2::new(x, group.bottom() - 32.0), 50, Joins),
        ("the title row", Pos2::new(x, OTHER_AT.top() + 12.0), 50, Beside(DockSide::Top)),
    ];
    check_all(&mut bed, &places);
}

/// A frame in the row under the canvas takes frames on every side, in bands as narrow as a column's.
#[trial]
fn a_frame_beside_the_canvas_takes_frames_in_narrow_bands_on_every_side() {
    let row = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![50], 0), Node::tabs(vec![55], 0));
    let tree = Node::split(Axis::Y, SplitSize::FixedSecond(260.0), Node::tabs(vec![PAGE], 0), row);
    let mut bed = bed(tree, Vec::new(), DockConfig::default());
    let (left, right, strip) = (shown(&bed, 50), shown(&bed, 55), sizes(&bed).strip);
    let places = [
        ("the start band", Pos2::new(right.left() + 18.0, right.center().y), 55, Beside(DockSide::Start)),
        ("past the start band", Pos2::new(right.left() + 30.0, right.center().y), 55, Joins),
        ("the end band", Pos2::new(left.right() - 18.0, left.center().y), 50, Beside(DockSide::End)),
        ("before the end band", Pos2::new(left.right() - 30.0, left.center().y), 50, Joins),
        ("the top band", Pos2::new(left.center().x, left.top() + strip + 18.0), 50, Beside(DockSide::Top)),
        ("under the top band", Pos2::new(left.center().x, left.top() + strip + 30.0), 50, Joins),
    ];
    check_all(&mut bed, &places);
}

/// With `side_edge_zones` a frame's bands are a fifth of its body deep on every side, and the nearer edge takes a corner.
#[trial]
fn a_frame_windows_frames_have_deep_bands_that_meet_diagonally() {
    let rest = Node::split(Axis::Y, SplitSize::Ratio(0.5), Node::tabs(vec![30], 0), Node::tabs(vec![40], 0));
    let tree = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![20], 0), rest);
    let mut bed = bed(tree, Vec::new(), DockConfig::default().side_edge_zones(true));
    let sizes = sizes(&bed);
    let group = shown(&bed, 30);
    let body = group.with_min_y(group.top() + sizes.strip);
    let depth = (body.width().min(body.height()) * 0.2).clamp(sizes.zone_depth, sizes.zone_depth * 2.0);
    let (x, y, inside, past) = (body.center().x, body.center().y, depth - 5.0, depth + 5.0);
    let places = [
        ("the start zone", Pos2::new(body.left() + inside, y), 30, Beside(DockSide::Start)),
        ("past the start zone", Pos2::new(body.left() + past, y), 30, Joins),
        ("the end zone", Pos2::new(body.right() - inside, y), 30, Beside(DockSide::End)),
        ("the top zone", Pos2::new(x, body.top() + inside), 30, Beside(DockSide::Top)),
        ("under the top zone", Pos2::new(x, body.top() + past), 30, Joins),
        ("the bottom zone", Pos2::new(x, body.bottom() - inside), 30, Beside(DockSide::Bottom)),
        ("above the bottom zone", Pos2::new(x, body.bottom() - past), 30, Joins),
        ("a corner nearer the start", Pos2::new(body.left() + 20.0, body.bottom() - 34.0), 30, Beside(DockSide::Start)),
        ("a corner nearer the bottom", Pos2::new(body.left() + 34.0, body.bottom() - 20.0), 30, Beside(DockSide::Bottom)),
        ("the tab row", Pos2::new(x, group.top() + sizes.strip * 0.5), 30, Joins),
    ];
    check_all(&mut bed, &places);
}

/// Groups that show only their tab rows: each row joins, a drop on the line between them goes there, and one in the empty
/// room under the last goes below it.
#[trial]
fn minimized_groups_join_on_their_rows_and_the_room_under_them_takes_a_group() {
    let mut closed = column(&[20, 30]);
    closed.groups.iter_mut().for_each(|group| group.minimized = true);
    let mut bed = bed(docked(vec![closed]), Vec::new(), DockConfig::default());
    let (first, second) = (tab(&bed, 20).center(), tab(&bed, 30).center());
    let x = ROOM.x - 60.0;
    let line = (first.y + second.y) * 0.5;
    let places = [
        ("the first row", Pos2::new(x, first.y), 20, Joins),
        ("the line between the rows", Pos2::new(x, line), 30, Beside(DockSide::Top)),
        ("the second row", Pos2::new(x, second.y), 30, Joins),
        ("the room under the rows", Pos2::new(x, ROOM.y * 0.6), 30, Beside(DockSide::Bottom)),
    ];
    check_all(&mut bed, &places);
}

/// A column collapsed to icons beside an expanded one, in both directions of reading: its bar and its foot take a group,
/// its icons join, and its edge bands reach only a little into the icons and further over the canvas.
#[trial]
fn a_collapsed_columns_edges_leave_its_icons_to_the_join() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let icons = column(&[20, 30]).with_iconic(true);
        // Over the canvas in both directions.
        let source = Rect::from_min_size(Pos2::new(420.0, 300.0), Vec2::new(160.0, 180.0));
        let mut bed = bed_from(source, docked(vec![column(&[40]), icons]), Vec::new(), DockConfig::default());
        bed.fixture.direction(direction).settle();
        let (first, second, open) = (icon(&bed, 20).center(), icon(&bed, 30).center(), shown(&bed, 40));
        // The icons lie between the canvas and the open column, `by` points from each edge of theirs.
        let width = 2.0 * if direction == Direction::Ltr { open.left() - first.x } else { first.x - open.right() };
        let sign = if direction == Direction::Ltr { 1.0 } else { -1.0 };
        let from_canvas = |by: f32| Pos2::new(first.x + sign * (by - width * 0.5), first.y);
        let from_open = |by: f32| Pos2::new(first.x + sign * (width * 0.5 - by), first.y);
        let places = [
            ("the first icon", first, 20, Joins),
            ("between the icons", first.lerp(second, 0.5), 30, Beside(DockSide::Top)),
            ("the bar", Pos2::new(first.x, 6.0), 20, Beside(DockSide::Top)),
            ("the foot", Pos2::new(first.x, ROOM.y * 0.6), 30, Beside(DockSide::Bottom)),
            ("the edge at the canvas", from_canvas(5.0), 20, Beside(DockSide::Start)),
            ("the icon past that edge", from_canvas(11.0), 20, Joins),
            ("the canvas by that edge", from_canvas(-13.0), 20, Beside(DockSide::Start)),
            ("the canvas past that edge", from_canvas(-22.0), 20, Floats),
            ("the edge at the open column", from_open(5.0), 20, Beside(DockSide::End)),
            ("the icon before that edge", from_open(13.0), 20, Joins),
        ];
        check(&mut bed, &[Unit::Panel, Unit::Window], &places);
    }
}

/// A column whose groups are taller than it takes drops at the groups its scroll shows.
#[trial]
fn a_scrolled_column_takes_drops_at_the_groups_it_shows() {
    let groups: Vec<usize> = (20..44).collect();
    let mut bed = bed(docked(vec![column(&groups)]), Vec::new(), DockConfig::default());
    let over = Pos2::new(ROOM.x - 100.0, ROOM.y * 0.5);
    bed.fixture.frame(vec![moved(over)]).frame(vec![wheel(-300.0)]).settle();
    assert!(shown(&bed, 20).bottom() < 0.0, "the first group is out of view: {:?}", shown(&bed, 20));
    let in_view = |bed: &Bed| {
        let group = groups.iter().copied().find(|group| shown(bed, *group).top() > ROOM.y * 0.4).expect("a group shows in the middle");
        (group, shown(bed, group))
    };
    for unit in UNITS {
        let (group, rect) = in_view(&bed);
        let row = Pos2::new(rect.center().x, rect.top() + sizes(&bed).strip * 0.5);
        check(&mut bed, &[unit], &[("the tab row of a group in view", row, group, Joins)]);
        let (group, rect) = in_view(&bed);
        let seam = Pos2::new(rect.center().x, rect.top() - 3.0);
        check(&mut bed, &[unit], &[("the seam over a group in view", seam, group, Beside(DockSide::Top))]);
    }
}

/// A drop that nothing takes floats over the canvas only. Over a panel, a window and the line between two panels it changes
/// nothing, and the key that floats a panel floats it there too. A dock that does not float such drops never does.
#[trial]
fn a_drop_nothing_takes_floats_over_the_canvas_and_changes_nothing_over_panels() {
    for floats in [true, false] {
        let row = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![ALONE], 0), Node::tabs(vec![ALONE + 1], 0));
        let tree = Node::split(Axis::Y, SplitSize::FixedSecond(260.0), Node::tabs(vec![PAGE], 0), row);
        let config = DockConfig::default().float_on_empty_drop(floats);
        let mut bed = bed(tree, vec![Floating::single(101, vec![50], 0, OTHER_AT)], config);
        let (alone, beside) = (shown(&bed, ALONE), shown(&bed, ALONE + 1));
        let line = Pos2::new((alone.right() + beside.left()) * 0.5, alone.center().y);
        let own = SOURCE_AT.center() + Vec2::new(0.0, 20.0);
        let canvas = Pos2::new(700.0, 200.0);
        let over_canvas = if floats { Floats } else { Stays };
        let places = [
            ("a panel that takes none", alone.center(), ALONE, Stays),
            ("the line between two panels", line, ALONE, Stays),
            ("its own group", own, ALONE, Stays),
            ("the canvas", canvas, ALONE, over_canvas),
        ];
        check(&mut bed, &[Unit::Panel], &places);
        check(&mut bed, &[Unit::Group], &[places[0], places[1], places[3]]);
        bed.fixture.hold(Modifiers::COMMAND);
        let held = places.map(|(place, at, target, _)| (place, at, target, Floats));
        check(&mut bed, &[Unit::Panel], &held);
        bed.fixture.hold(Modifiers::NONE);
    }
}

/// A dock that lies over the canvas is a panel, not the canvas: a drop nothing takes over it changes nothing.
#[trial]
fn a_drop_nothing_takes_over_a_dock_over_the_canvas_changes_nothing() {
    let mut bed = bed(docked(vec![column(&[ALONE])]), Vec::new(), DockConfig::default().docks_over_canvas(true));
    let dock = shown(&bed, ALONE);
    assert!(shown(&bed, PAGE).contains_rect(dock), "the dock lies over the canvas");
    let places = [("the dock", dock.center(), ALONE, Stays), ("the canvas", Pos2::new(500.0, 400.0), ALONE, Floats)];
    check(&mut bed, &[Unit::Panel, Unit::Group], &places);
}

/// The target under the pointer stays until the pointer is 4 past its border, whatever is dragged; without it before, the
/// same place is the neighbour's. A layout that changes in the drag keeps the hold, and Escape ends it.
#[trial]
fn the_target_stays_until_the_pointer_is_clear_of_its_border() {
    let mut bed = bed(docked(vec![column(&[20]), column(&[40])]), Vec::new(), DockConfig::default());
    let group = shown(&bed, 20);
    let at = |by: f32| Pos2::new(group.left() + by, group.center().y);
    let (band, near, clear) = (at(20.0), at(26.5), at(30.0));
    let new_column = Beside(DockSide::Start);
    for unit in UNITS {
        for (path, expected) in [
            (vec![near], Joins),
            (vec![band, near], new_column),
            (vec![band, near, clear], Joins),
            (vec![band, near, clear, near], Joins),
            (vec![band, near, band, near], new_column),
        ] {
            assert_eq!(drop_along(&mut bed, unit, &path, 20), expected, "{unit:?} along {path:?}, the border at {:?}", at(24.0));
        }
    }

    // The corner of the middle, from below it to beside it.
    let corner = Pos2::new(group.left() + 24.0, group.bottom() - 24.0);
    for step in 0..=6 {
        let past = corner + 3.7 * Vec2::angled(std::f32::consts::FRAC_PI_2 * (1.0 + step as f32 / 6.0));
        assert_ne!(drop_along(&mut bed, Unit::Panel, &[past], 20), Joins, "{past:?} lies past the corner {corner:?}");
        assert_eq!(drop_along(&mut bed, Unit::Panel, &[group.center(), past], 20), Joins, "{past:?} is near the corner {corner:?}");
    }

    let before = bed.workspace.borrow().layout().clone();
    let from = handle(&bed, Unit::Panel);
    hold_at(&mut bed, from, band);
    bed.fixture.frame(vec![moved(near)]).key(Key::Escape, Modifiers::NONE);
    assert!(drag::mark(bed.fixture.ctx()).is_none(), "Escape ends the drag");
    bed.fixture.frame(vec![release(near)]).settle();
    assert_eq!(*bed.workspace.borrow().layout(), before, "and drops nothing");
    assert_eq!(drop_along(&mut bed, Unit::Panel, &[near], 20), Joins, "the next drag starts without a hold");

    hold_at(&mut bed, from, band);
    bed.fixture.frame(vec![moved(near)]);
    let mut changed = Workspace::clone(&bed.workspace.borrow());
    changed.apply(Action::set_minimized(40, true), false, |_| Permissions::ALL).expect("the other column's group minimizes");
    *bed.workspace.borrow_mut() = Arc::new(changed);
    bed.fixture.idle(2).frame(vec![release(near)]).settle();
    let after = bed.workspace.borrow().layout().clone();
    assert_eq!(landed(&before, &after, 20), new_column, "a layout changed in the drag keeps the hold: {after:?}");
}
