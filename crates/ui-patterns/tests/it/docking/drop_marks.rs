//! How a dock marks a drop: a line for one between two things, the area it takes for any other, and in a frame window the
//! zones of the group under the pointer.

use super::drop_areas::{DRAGGED, PAGE, REST, ROOM, column, docked, icon, shown, sizes};
use super::drop_preview::{Bed, Canvas, bed_in, bed_maximizing, hold_at, tab};
use craft_behavior::dock::{Floating, Layout, Node, SplitSize, Workspace};
use craft_behavior::{Axis, DockSide};
use craft_theme::Size;
use craft_ui::docking::{ColumnCards, DockConfig, DropMarks, IconicMode};
use craft_ui::runtime::drag::{self, DropMark, DropZones};
use craft_ui::runtime::env::Direction;
use craft_ui::testing::pointer::{moved, release};
use craft_ui::testing::trial;
use egui::{Pos2, Rect, Shape, Vec2};
use std::sync::Arc;

/// The window a drag starts from and the one beside it, over the canvas in both directions of reading.
const SOURCE_AT: Rect = Rect { min: Pos2::new(420.0, 340.0), max: Pos2::new(580.0, 480.0) };
const OTHER_AT: Rect = Rect { min: Pos2::new(420.0, 40.0), max: Pos2::new(580.0, 300.0) };
/// How far past a border the pointer keeps its target.
const HOLD: f32 = 4.0;

/// What is dragged out of the source window.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Unit {
    Tab,
    Group,
    /// A panel's icon in a collapsed window of two groups.
    Icon,
    /// The window of one group, by its title row.
    Window,
    /// The window of two groups, by its title row.
    Stack,
}

const UNITS: [Unit; 5] = [Unit::Tab, Unit::Group, Unit::Icon, Unit::Window, Unit::Stack];

/// What a mark shows.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shows {
    /// A line across, between two heights.
    Level(f32, f32),
    /// An upright line, between two places from left to right.
    Upright(f32, f32),
    /// The area alone.
    Area,
    /// A line across, between two heights, of a group whose own rect is not known: a column shows its icons alone.
    Icon(f32, f32),
}

use Shows::{Area, Icon, Level, Upright};

/// `root` under the window `unit` starts from and `others`. The canvas takes a row under it.
fn bed_for(unit: Unit, root: Node<usize>, others: Vec<Floating<usize>>, config: DockConfig) -> Bed {
    let source = match unit {
        Unit::Tab | Unit::Group | Unit::Window => Floating::single(100, vec![DRAGGED, REST], 0, SOURCE_AT),
        Unit::Icon => Floating::new(100, column(&[DRAGGED, REST]).with_iconic(true), SOURCE_AT),
        Unit::Stack => Floating::new(100, column(&[DRAGGED, REST]), SOURCE_AT),
    };
    let floating = std::iter::once(source).chain(others).collect();
    bed_in(ROOM, Layout::new(Some(root), floating), Canvas { canvases: &[PAGE], splits: true }, config)
}

/// Where a press starts a drag of `unit`.
fn handle(bed: &Bed, unit: Unit) -> Pos2 {
    match unit {
        Unit::Tab => tab(bed, DRAGGED).center(),
        Unit::Group => {
            let (first, last) = (tab(bed, DRAGGED), tab(bed, REST));
            Pos2::new(last.center().x + (last.center().x - first.center().x).signum() * (last.width() * 0.5 + 8.0), last.center().y)
        }
        Unit::Icon => icon(bed, DRAGGED).center(),
        Unit::Window | Unit::Stack => SOURCE_AT.min + Vec2::new(40.0, 12.0),
    }
}

/// The marks at `places` in one drag from `from`, each far from the one before. The layout goes back to the one before.
fn marks_at(bed: &mut Bed, from: Pos2, places: impl IntoIterator<Item = Pos2>) -> Vec<Option<DropMark>> {
    let before = bed.workspace.borrow().layout().clone();
    let (mut marks, mut last) = (Vec::new(), from);
    for at in places {
        if marks.is_empty() {
            hold_at(bed, from, at);
        }
        bed.fixture.frame(vec![moved(at)]).idle(1);
        marks.push(drag::mark(bed.fixture.ctx()));
        last = at;
    }
    bed.fixture.frame(vec![release(last)]).settle();
    *bed.workspace.borrow_mut() = Arc::new(Workspace::new(before));
    bed.fixture.settle();
    marks
}

fn mark_at(bed: &mut Bed, from: Pos2, at: Pos2) -> Option<DropMark> {
    marks_at(bed, from, [at]).pop().flatten()
}

/// Whether `mark` is what `shows` says. The room of a line's name starts at the line, in the direction of reading.
fn is(mark: Option<DropMark>, shows: Shows, rtl: bool) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() <= 0.5;
    let within = |at: f32, from: f32, to: f32| at >= from.min(to) - 0.5 && at <= from.max(to) + 0.5;
    match (mark, shows) {
        (Some(DropMark::Region { .. }), Area) => true,
        (Some(DropMark::Line { from, to, .. }), Icon(above, below)) => from.y == to.y && within(from.y, above, below),
        (Some(DropMark::Slot { area, line: Some([from, to]), .. }), Level(above, below)) => {
            from.y == to.y && within(from.y, above, below) && near(area.top(), from.y) && near(area.width(), (to.x - from.x).abs())
        }
        (Some(DropMark::Slot { area, line: Some([from, to]), .. }), Upright(one, other)) => {
            let start = if rtl { area.right() } else { area.left() };
            from.x == to.x && within(from.x, one, other) && near(start, from.x) && near(area.height(), (to.y - from.y).abs())
        }
        _ => false,
    }
}

/// Drags from `from` to every place and compares the mark with what the table says.
fn check(bed: &mut Bed, what: &str, from: Pos2, rtl: bool, places: &[(&str, Pos2, Shows)]) {
    let mut wrong = Vec::new();
    let marks = marks_at(bed, from, places.iter().map(|(_, at, _)| *at));
    for ((place, at, shows), mark) in places.iter().zip(marks) {
        if !is(mark, *shows, rtl) {
            wrong.push(format!("{what} at {place} ({at:?}): {mark:?}, not {shows:?}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// The canvas over the row of `55`, beside a dock of `[20, 30]` at the window edge and `[40]`, under a window of two groups;
/// every place there that takes a drop, with its mark.
fn check_docked(unit: Unit, direction: Direction, density: Size, cards: ColumnCards) {
    let rtl = direction == Direction::Rtl;
    let Node::Split { second: dock, .. } = docked(vec![column(&[20, 30]), column(&[40])]) else { unreachable!("the canvas beside a dock") };
    let page = Node::split(Axis::Y, SplitSize::FixedSecond(200.0), Node::tabs(vec![PAGE], 0), Node::tabs(vec![55], 0));
    let root = Node::split(Axis::X, SplitSize::FixedSecond(410.0), page, *dock);
    let other = Floating::new(101, column(&[51, 52]), OTHER_AT);
    let mut bed = bed_for(unit, root, vec![other], DockConfig::default().column_cards(cards));
    bed.fixture.direction(direction).density(density).settle();
    let [top, last, inner, page, row, over, under] = [20, 30, 40, PAGE, 55, 51, 52].map(|panel| shown(&bed, panel));
    let sizes = sizes(&bed);
    // `by` points into a rect from the edge where reading starts, and from the one where it ends.
    let from_start = |rect: Rect, by: f32| if rtl { rect.right() - by } else { rect.left() + by };
    let from_end = |rect: Rect, by: f32| if rtl { rect.left() + by } else { rect.right() - by };
    let (seam, columns) = (Level(top.bottom(), last.top()), Upright(from_end(inner, 0.0), from_start(top, 0.0)));
    let places = [
        ("the seam of two groups", Pos2::new(top.center().x, last.top() - 6.0), seam),
        ("the bottom band of the first group", Pos2::new(top.center().x, top.bottom() - 18.0), seam),
        ("the start band of the outer column", Pos2::new(from_start(top, 18.0), top.center().y), columns),
        ("the end band of the inner column", Pos2::new(from_end(inner, 18.0), inner.center().y), columns),
        (
            "the start band of the inner column",
            Pos2::new(from_start(inner, 18.0), inner.center().y),
            Upright(from_end(page, 0.0), from_start(inner, 0.0)),
        ),
        ("the line under the canvas", Pos2::new(page.center().x, page.bottom() - 1.0), Level(page.bottom(), row.top())),
        ("the seam of a window's groups", Pos2::new(over.center().x, under.top() - 6.0), Level(over.bottom(), under.top())),
        ("the end band of the outer column", Pos2::new(from_end(top, 18.0), top.center().y), Area),
        ("the bar of a column", Pos2::new(top.center().x, sizes.bar * 0.5), Area),
        ("the bottom band of the last group", Pos2::new(last.center().x, last.bottom() - 18.0), Area),
        ("the middle of a group", inner.center(), Area),
        ("the tab row of a group", Pos2::new(inner.center().x, inner.top() + sizes.strip * 0.5), Area),
        ("the end band of the row", Pos2::new(from_end(row, 18.0), row.center().y), Area),
        ("the top band of the row", Pos2::new(row.center().x, row.top() + sizes.strip + 12.0), Area),
        ("the title row of a window", Pos2::new(over.center().x, OTHER_AT.top() + 12.0), Area),
        ("the bottom band of a window", Pos2::new(under.center().x, under.bottom() - 18.0), Area),
    ];
    let (what, from) = (format!("{unit:?}, {direction:?}, {density:?}, {cards:?}"), handle(&bed, unit));
    check(&mut bed, &what, from, rtl, &places);
}

/// Between two groups, two columns, the dock and the canvas, or the canvas and the row under it a line shows where the drop
/// goes in, whatever is dragged. First or last in a column, at the window edge, in a join and in a split of a frame the area
/// shows.
#[trial]
fn a_drop_between_two_things_marks_a_line_and_any_other_its_area() {
    for unit in UNITS {
        check_docked(unit, Direction::Ltr, Size::Compact, ColumnCards::None);
    }
}

#[trial]
fn a_drop_marks_the_same_right_to_left_in_comfortable_density_and_in_cards() {
    check_docked(Unit::Tab, Direction::Rtl, Size::Compact, ColumnCards::None);
    check_docked(Unit::Stack, Direction::Rtl, Size::Compact, ColumnCards::None);
    check_docked(Unit::Tab, Direction::Ltr, Size::Comfortable, ColumnCards::None);
    check_docked(Unit::Tab, Direction::Ltr, Size::Compact, ColumnCards::All);
}

/// A collapsed column marks a line between its icons and at both of its edges, and over its bar and in the room under its
/// icons a line above the first or below the last.
#[trial]
fn a_collapsed_column_marks_a_line_between_its_icons_and_at_its_edges() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        for unit in [Unit::Tab, Unit::Icon, Unit::Stack] {
            let icons = column(&[20, 30]).with_iconic(true);
            let mut bed = bed_for(unit, docked(vec![column(&[40]), icons]), Vec::new(), DockConfig::default());
            bed.fixture.direction(direction).settle();
            let rtl = direction == Direction::Rtl;
            let (first, second, open, page) = (icon(&bed, 20), icon(&bed, 30), shown(&bed, 40), shown(&bed, PAGE));
            let x = first.center().x;
            let (at_open, at_page) = if rtl { (open.right(), page.left()) } else { (open.left(), page.right()) };
            let toward = |edge: f32, by: f32| Pos2::new(edge + (x - edge).signum() * by, first.center().y);
            let places = [
                ("between the icons", first.center().lerp(second.center(), 0.5), Icon(first.bottom(), second.top())),
                ("the edge at the canvas", toward(at_page, 8.0), Upright(at_page, if rtl { first.right() } else { first.left() })),
                ("the edge at the open column", toward(at_open, 8.0), Upright(at_open, if rtl { first.left() } else { first.right() })),
                ("the bar", Pos2::new(x, 6.0), Icon(first.top() - 12.0, first.top())),
                ("the foot", Pos2::new(x, ROOM.y * 0.6), Icon(second.bottom(), second.bottom() + 10.0)),
                ("an icon", first.center(), Area),
            ];
            let (what, from) = (format!("{unit:?}, {direction:?}"), handle(&bed, unit));
            check(&mut bed, &what, from, rtl, &places);
        }
    }
}

/// A rail and what stands beside it are one column: a new column beside them marks its line past the rail, also from the side
/// of the group next to the rail, and nothing goes between the two.
#[trial]
fn a_column_beside_its_rail_marks_a_new_column_past_the_rail() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let config = DockConfig::default().iconic_mode(IconicMode::Rail);
        let mut bed = bed_for(Unit::Tab, docked(vec![column(&[20]), column(&[30])]), Vec::new(), config);
        bed.fixture.direction(direction).settle();
        let rtl = direction == Direction::Rtl;
        let (outer, inner, page) = (shown(&bed, 20), shown(&bed, 30), shown(&bed, PAGE));
        let icon = icon(&bed, 30);
        // The side of a rect toward the window edge or toward the canvas, `by` points inside it.
        let toward_edge = |rect: Rect, by: f32| if rtl { rect.left() + by } else { rect.right() - by };
        let toward_page = |rect: Rect, by: f32| if rtl { rect.right() - by } else { rect.left() + by };
        let (past_rail, at_page) = (toward_page(outer, 0.0), toward_edge(page, 0.0));
        // Under the window the drag starts from.
        let y = (SOURCE_AT.bottom() + inner.bottom()) * 0.5;
        let places = [
            ("the side of the group at its rail", Pos2::new(toward_edge(inner, 3.0), y), Upright(past_rail - 8.0, past_rail + 8.0)),
            ("the rail's far edge", Pos2::new(past_rail, y), Upright(past_rail - 8.0, past_rail + 8.0)),
            ("the side of the group at the canvas", Pos2::new(toward_page(inner, 3.0), y), Upright(at_page - 8.0, at_page + 8.0)),
            ("an icon of the rail beside the group", Pos2::new(toward_page(icon, 2.0), icon.center().y), Area),
            ("the side of the outer group at its rail", Pos2::new(toward_edge(outer, 3.0), y), Area),
        ];
        let from = handle(&bed, Unit::Tab);
        check(&mut bed, &format!("{direction:?}"), from, rtl, &places);
    }
}

/// A group that moves inside its own column is between two others only when one stays above it and one below.
#[trial]
fn a_group_moved_in_its_own_column_marks_a_line_only_between_two_others() {
    let mut bed = bed_for(Unit::Tab, docked(vec![column(&[20, 30, 40])]), Vec::new(), DockConfig::default());
    let [first, second, third] = [20, 30, 40].map(|panel| shown(&bed, panel));
    let x = first.center().x;
    let foot = |group: Rect| Pos2::new(x, group.bottom() - 18.0);
    let (first_tab, third_tab) = (tab(&bed, 20).center(), tab(&bed, 40).center());
    check(
        &mut bed,
        "the last group",
        third_tab,
        false,
        &[("the first seam", Pos2::new(x, second.top() - 6.0), Level(first.bottom(), second.top())), ("the bar", Pos2::new(x, 6.0), Area)],
    );
    check(
        &mut bed,
        "the first group",
        first_tab,
        false,
        &[
            ("the bottom band of the second group", foot(second), Level(second.bottom(), third.top())),
            ("the bottom band of the last group", foot(third), Area),
        ],
    );
}

/// The group of `[30, 31]` among other frames on all four sides, away from the window's edges.
fn frames(unit: Unit, others: Vec<Floating<usize>>, config: DockConfig) -> Bed {
    let side = Node::split(Axis::Y, SplitSize::Ratio(0.5), Node::tabs(vec![40], 0), Node::tabs(vec![41], 0));
    let middle = Node::split(Axis::Y, SplitSize::Ratio(0.7), Node::tabs(vec![30, 31], 0), Node::tabs(vec![42], 0));
    let rest = Node::split(Axis::X, SplitSize::Ratio(0.7), middle, side);
    let tree = Node::split(
        Axis::Y,
        SplitSize::Ratio(0.15),
        Node::tabs(vec![43], 0),
        Node::split(Axis::X, SplitSize::Ratio(0.2), Node::tabs(vec![20], 0), rest),
    );
    bed_for(unit, tree, others, config.side_edge_zones(true))
}

/// The zones of a mark in a frame window, with whether it has the area the drop takes, and shows a tab line.
fn zones_of(mark: Option<DropMark>) -> (DropZones, bool, bool) {
    match mark {
        Some(DropMark::Zones { zones, area, line, .. }) => (zones, area.is_some(), line.is_some()),
        mark => panic!("the group shows its zones: {mark:?}"),
    }
}

/// How far `at` lies outside the shape of `corners`, which go around it.
fn off(corners: [Pos2; 4], at: Pos2) -> f32 {
    let middle = corners[0].lerp(corners[2], 0.5);
    let out = |(one, other): (Pos2, Pos2)| {
        let normal = (other - one).rot90().normalized();
        let side = normal.dot(at - one);
        if normal.dot(middle - one) > 0.0 { -side } else { side }
    };
    (0..4).map(|corner| out((corners[corner], corners[(corner + 1) % 4]))).fold(f32::MIN, f32::max)
}

/// In a frame window the zone that is filled is the one under the pointer, in the corners too, with every zone of the group.
#[trial]
fn a_frame_window_shows_the_zones_of_the_group_with_the_one_under_the_pointer_filled() {
    for (unit, direction) in [(Unit::Tab, Direction::Ltr), (Unit::Stack, Direction::Ltr), (Unit::Icon, Direction::Rtl)] {
        let mut bed = frames(unit, Vec::new(), DockConfig::default());
        bed.fixture.direction(direction).settle();
        let group = *bed.shown.borrow().get(&vec![30, 31]).expect("the group shows");
        let body = group.with_min_y(group.top() + sizes(&bed).strip);
        let from = handle(&bed, unit);
        // A window that is not dragged stays over the group.
        let covered = |at: Pos2| unit != Unit::Stack && SOURCE_AT.expand(HOLD * 2.0).contains(at);
        let grid = (0..64).map(|at| body.shrink(3.0).lerp_inside(Vec2::new((at % 8) as f32 / 7.0, (at / 8) as f32 / 7.0)));
        let points: Vec<Pos2> = grid.filter(|at| !covered(*at)).collect();
        let mut hits = Vec::new();
        for (at, mark) in points.iter().zip(marks_at(&mut bed, from, points.iter().copied())) {
            let (zones, placed, _) = zones_of(mark);
            let shapes: Vec<_> = zones.shapes().collect();
            // The middle with the tab row, and the four sides.
            assert!(placed && shapes.len() == 6, "{unit:?} at {at:?}: every zone, and the area: {shapes:?}");
            let filled: Vec<_> = shapes.iter().filter(|shape| shape.hit).collect();
            assert!(filled.iter().any(|shape| off(shape.corners, *at) <= HOLD), "{unit:?}: {at:?} lies in what is filled: {filled:?}");
            if !hits.contains(&filled[0].side) {
                hits.push(filled[0].side);
            }
        }
        assert_eq!(hits.len(), 5, "{unit:?}: every zone takes a drop: {hits:?}");
    }
}

/// The zones are painted: the one that takes the drop filled, so what lies under it still shows, and the slanted edges as
/// lines. The area the drop takes has no outline: every line in the mark's colour is a thin one of the zones. The panel's
/// name stays in the group's tab row for every zone.
#[trial]
fn a_frame_window_paints_the_zones_it_marks() {
    let mut bed = frames(Unit::Tab, Vec::new(), DockConfig::default());
    let group = *bed.shown.borrow().get(&vec![30, 31]).expect("the group shows");
    let from = handle(&bed, Unit::Tab);
    let (tab_row, name) = (group.with_max_y(group.top() + sizes(&bed).strip), format!("Panel {DRAGGED}"));
    let mut names = Vec::new();
    let places = [
        (DockSide::Start, Pos2::new(group.left() + 10.0, group.center().y)),
        (DockSide::End, Pos2::new(group.right() - 10.0, group.center().y)),
        (DockSide::Bottom, Pos2::new(group.center().x, group.bottom() - 10.0)),
        (DockSide::Center, group.center()),
    ];
    hold_at(&mut bed, from, places[0].1);
    for (side, at) in places {
        bed.fixture.frame(vec![moved(at)]).idle(1);
        let (zones, _, tab_line) = zones_of(drag::mark(bed.fixture.ctx()));
        let hit = zones.shapes().find(|shape| shape.hit).expect("a zone takes the drop");
        assert!(hit.side == side && !tab_line, "{side:?}: {zones:?}");
        let painted = bed.fixture.frame_shapes();
        let fill = |shape: &Shape| matches!(shape, Shape::Path(path) if path.points == hit.corners && (1..u8::MAX).contains(&path.fill.a()));
        assert!(painted.iter().any(fill), "{side:?}: the zone is filled");
        let slants: Vec<_> = painted
            .iter()
            .filter_map(|shape| match shape {
                Shape::LineSegment { points: [a, b], stroke } if a.x != b.x && a.y != b.y => Some(*stroke),
                _ => None,
            })
            .collect();
        assert!(slants.len() >= 4, "{side:?}: an edge slants in every corner: {slants:?}");
        let thick = |shape: &&Shape| matches!(shape, Shape::Rect(line) if line.fill == slants[0].color && line.rect.size().min_elem() > slants[0].width + 0.5);
        let thick: Vec<_> = painted.iter().filter(thick).collect();
        assert!(thick.is_empty(), "{side:?}: the area has no outline: {thick:?}");
        // The window the drag starts from shows the panel's tab over the group.
        names.extend(painted.iter().filter_map(|shape| match shape {
            Shape::Text(text) if text.galley.text() == name && !SOURCE_AT.contains(text.pos) => Some(text.pos),
            _ => None,
        }));
    }
    assert!(names.len() == places.len() && names.iter().all(|at| *at == names[0] && tab_row.contains(*at)), "one place for the name: {names:?}");
}

/// What a frame window marks besides a zone of a docked group: a floating window has two zones, a tab that moves in its own
/// row a tab line and no filled zone, and the window's edge the area alone. A panel that takes no others shows no zone that
/// takes nothing. `DropMarks::Lines` keeps its lines.
#[trial]
fn a_frame_window_marks_only_the_zones_that_take_the_drop() {
    let mut bed = frames(Unit::Tab, vec![Floating::single(101, vec![50], 0, OTHER_AT)], DockConfig::default());
    let from = handle(&bed, Unit::Tab);
    let over = shown(&bed, 50);
    let sides = |zones: DropZones| zones.shapes().map(|shape| (shape.side, shape.hit)).collect::<Vec<_>>();
    let (zones, placed, _) = zones_of(mark_at(&mut bed, from, over.center()));
    assert_eq!(sides(zones), [(DockSide::Bottom, false), (DockSide::Center, true), (DockSide::Center, true)]);
    assert!(placed);

    let (own, next) = (tab(&bed, 30), tab(&bed, 31));
    let (zones, placed, line) = zones_of(mark_at(&mut bed, own.center(), Pos2::new(next.right() - 3.0, next.center().y)));
    assert!(sides(zones).iter().all(|(side, hit)| *side != DockSide::Center && !hit), "a tab moves in its row: {:?}", sides(zones));
    assert!(line && !placed, "and shows only the place it goes to");

    let mark = mark_at(&mut bed, from, Pos2::new(ROOM.x - 1.0, ROOM.y * 0.5));
    assert!(matches!(mark, Some(DropMark::Region { .. })), "the window's edge has no zones: {mark:?}");

    let mut bed = frames(Unit::Tab, Vec::new(), DockConfig::default().drop_marks(DropMarks::Lines));
    let group = shown(&bed, 40);
    let mark = mark_at(&mut bed, from, Pos2::new(group.left() + 10.0, group.center().y));
    assert!(matches!(mark, Some(DropMark::Slot { line: Some(_), .. })), "an app that asks for lines has them: {mark:?}");
}

/// A maximized frame takes a tab of its own beside it, in the zones it shows.
#[trial]
fn a_maximized_frame_shows_its_zones_and_splits() {
    let tree = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![30, 31], 0), Node::tabs(vec![40], 0));
    let config = DockConfig::default().side_edge_zones(true);
    let mut bed = bed_maximizing(Some(30), ROOM, Layout::new(Some(tree), Vec::new()), Canvas { canvases: &[], splits: false }, config);
    let group = *bed.shown.borrow().get(&vec![30, 31]).expect("the maximized frame shows");
    assert!(group.width() > ROOM.x * 0.9, "alone: {group:?}");
    let (from, to) = (tab(&bed, 31).center(), Pos2::new(group.left() + 50.0, group.center().y));
    hold_at(&mut bed, from, to);
    let (zones, ..) = zones_of(drag::mark(bed.fixture.ctx()));
    assert!(zones.shapes().any(|shape| shape.hit && shape.side == DockSide::Start), "the start zone is filled: {zones:?}");
    bed.fixture.frame(vec![release(to)]).settle();
    let layout = bed.workspace.borrow().layout().clone();
    assert!(layout.place(&31) != layout.place(&30) && layout.floating.is_empty(), "the tab has a frame of its own: {layout:?}");
}
