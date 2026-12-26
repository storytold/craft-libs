//! A dock that marks drops with lines (`DropMarks::Lines`): the edge a panel docks at, the group it joins, and nothing for
//! a float.

use super::Numbered;
use super::drop_preview::{Bed, Panels, ROOM, SLACK, Shown, drop_tab, group_rect, hold_tab_at, row, same, tab};
use craft_behavior::Axis;
use craft_behavior::dock::{Column, DockEdge, Group, Layout, Node, SplitSize, Workspace};
use craft_ui::contract::{Bind, PlainData, Tracked};
use craft_ui::docking::{DockConfig, DockGrid, DropMarks, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::drag::{self, DropMark};
use craft_ui::style::StyleCx;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use egui::{Modifiers, Pos2, Rect, Shape};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// `[1, 2]` beside `[3]`, under `[4]`, in a dock that marks drops with `marks`.
fn bed_marking(marks: DropMarks) -> Bed {
    bed_of(marks, Node::split(Axis::Y, SplitSize::Ratio(0.3), Node::tabs(vec![4], 0), row()), Numbered)
}

/// `root` with the panels of `specs`, in a dock that marks drops with `marks`.
fn bed_of(marks: DropMarks, root: Node<usize>, specs: impl PanelSpecs<usize> + 'static) -> Bed {
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let shown: Shown = Rc::default();
    let (held, seen, specs) = (Rc::clone(&workspace), Rc::clone(&shown), Tracked::new(specs));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        let mut panels = Panels { shown: Rc::clone(&seen) };
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default().drop_marks(marks)).show(ui);
        *held.borrow_mut() = workspace;
    });
    fixture.room(ROOM).settle();
    Bed { fixture, workspace, shown }
}

/// The filled rects the frame painted, without the panels' own: those inside `area` and at least half as large.
fn washes(bed: &mut Bed, area: Rect) -> usize {
    let covers = |rect: Rect| area.expand(SLACK).contains_rect(rect) && rect.area() > area.area() * 0.5;
    bed.fixture
        .frame_shapes()
        .iter()
        .filter(|shape| matches!(shape, Shape::Rect(rect) if covers(rect.rect) && rect.fill != egui::Color32::TRANSPARENT))
        .count()
}

/// The bands of the frame around `area` that the frame painted: rects in the drop mark's colour as long as one of its
/// sides. A tab's own underline has that colour too, but is shorter.
fn frame_bands(bed: &mut Bed, area: Rect) -> usize {
    let ink = StyleCx::with_root(bed.fixture.ctx(), |cx| cx.color(cx.tokens.color.accent.indicator).egui());
    let along = |rect: Rect| area.expand(SLACK).contains_rect(rect) && (rect.width() > area.width() * 0.9 || rect.height() > area.height() * 0.9);
    bed.fixture.frame_shapes().iter().filter(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == ink && along(rect.rect))).count()
}

/// Whether the frame painted a translucent tint over the whole of `strip`.
fn tinted(bed: &mut Bed, strip: Rect) -> bool {
    let tint = |fill: egui::Color32| (1..u8::MAX).contains(&fill.a());
    bed.fixture.frame_shapes().iter().any(|shape| matches!(shape, Shape::Rect(rect) if same(rect.rect, strip) && tint(rect.fill)))
}

/// With `DropMarks::Lines` a drop beside a group or at the layout's edge marks a line along that edge, as long as the
/// row it makes, and paints no area.
#[trial]
fn a_dock_that_marks_lines_marks_the_edge_a_drop_goes_in_at() {
    let mut bed = bed_marking(DropMarks::Lines);
    let right = group_rect(&bed, 3);
    let to = Pos2::new(right.center().x, right.bottom() - right.height() * 0.2);
    let mark = drop_tab(&mut bed, 2, to);
    let DropMark::Slot { area, line: Some([from, end]), .. } = mark else { panic!("a side drop marks a line: {mark:?}") };
    let placed = group_rect(&bed, 2);
    assert!(same(area, placed), "the slot {area:?} is the rect the panel took: {placed:?}");
    assert!((from.y - right.bottom()).abs() <= SLACK && from.y == end.y, "the line runs along the group's bottom edge: {from:?} {end:?}");
    assert!((from.x - placed.left()).abs() <= SLACK && (end.x - placed.right()).abs() <= SLACK, "as long as the new row {placed:?}");

    let mut bed = bed_marking(DropMarks::Lines);
    let to = Pos2::new(group_rect(&bed, 3).center().x, ROOM.y - 2.0);
    hold_tab_at(&mut bed, 2, to);
    let mark = drag::mark(bed.fixture.ctx());
    let Some(DropMark::Slot { area, line: Some([from, end]), .. }) = mark else { panic!("an edge drop marks a line: {mark:?}") };
    assert!(from.y >= area.bottom() - SLACK && (end.x - from.x - area.width()).abs() <= SLACK, "along the bottom edge {area:?}: {from:?} {end:?}");
    assert!((area.width() - ROOM.x).abs() <= SLACK, "the new row is as wide as the layout: {area:?}");
    // The band is in the drop mark's colour; the halo under it is the panel surface's.
    let ink = StyleCx::with_root(bed.fixture.ctx(), |cx| cx.color(cx.tokens.color.accent.indicator).egui());
    let band = |rect: Rect| rect.width() >= area.width() && rect.height() < 8.0 && (rect.center().y - from.y).abs() <= SLACK;
    let painted = bed.fixture.frame_shapes().iter().any(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == ink && band(rect.rect)));
    assert!(painted && washes(&mut bed, area) == 0, "the line is painted and the area is not");
    bed.fixture.frame(vec![release(to)]);
}

/// With `DropMarks::Lines` a line at the window's edge is moved in, so the whole of its band and halo shows.
#[trial]
fn a_dock_that_marks_lines_keeps_the_line_at_the_windows_edge_inside_the_window() {
    let mut bed = bed_marking(DropMarks::Lines);
    // The window is as tall as the dock, so the layout's bottom edge is the window's.
    bed.fixture.window(ROOM).settle();
    let to = Pos2::new(group_rect(&bed, 3).center().x, ROOM.y - 2.0);
    hold_tab_at(&mut bed, 2, to);
    let mark = drag::mark(bed.fixture.ctx());
    let Some(DropMark::Slot { area, line: Some([from, end]), .. }) = mark else { panic!("an edge drop marks a line: {mark:?}") };
    assert!((from.y - ROOM.y).abs() <= SLACK && from.y == end.y, "the line lies on the window's bottom edge: {from:?} {end:?}");
    // The band is in the drop mark's colour; the halo under it is the panel surface's.
    let ink = StyleCx::with_root(bed.fixture.ctx(), |cx| cx.color(cx.tokens.color.accent.indicator).egui());
    let bands: Vec<Rect> = bed
        .fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect)
                if rect.fill == ink
                    && rect.rect.width() >= area.width()
                    && rect.rect.height() < 8.0
                    && (rect.rect.center().y - from.y).abs() < 8.0 =>
            {
                Some(rect.rect)
            }
            _ => None,
        })
        .collect();
    assert!(!bands.is_empty(), "the line's band is painted");
    assert!(bands.iter().all(|band| band.bottom() <= ROOM.y + SLACK), "all of the line shows inside the window: {bands:?}");
    assert!(bands.iter().any(|band| band.center().y < from.y - SLACK), "the line is moved in from the edge: {bands:?}");
    bed.fixture.frame(vec![release(to)]);
}

/// With `DropMarks::Lines` a tab join, over the strip or the middle of the group, marks the group's frame and its tab
/// strip; a reorder in the panel's own strip still marks its line only.
#[trial]
fn a_dock_that_marks_lines_marks_a_joined_group_and_its_tab_strip() {
    for over_strip in [true, false] {
        let mut bed = bed_marking(DropMarks::Lines);
        let (group, target) = (group_rect(&bed, 3), tab(&bed, 3));
        let to = if over_strip { Pos2::new(target.right() + 20.0, target.center().y) } else { group.center() };
        hold_tab_at(&mut bed, 2, to);
        let mark = drag::mark(bed.fixture.ctx());
        let Some(DropMark::Tabs { area, strip, line, .. }) = mark else { panic!("a tab join marks the group: {mark:?}") };
        assert!(same(area, group), "the frame {area:?} is the group as it was: {group:?}");
        assert!(
            group.expand(SLACK).contains_rect(strip) && strip.expand(SLACK).contains_rect(target) && strip.height() < group.height() / 2.0,
            "the strip {strip:?}"
        );
        assert!((strip.width() - group.width()).abs() <= SLACK, "the whole strip: {strip:?}");
        assert_eq!(line.is_some(), over_strip, "the tab's place shows where the pointer picks it");
        assert!(line.is_none_or(|[from, _]| (from.x - target.right()).abs() <= SLACK), "a tab added last goes in after {target:?}: {line:?}");
        assert_eq!((frame_bands(&mut bed, area), tinted(&mut bed, strip)), (4, true), "the frame and the tint over the strip are painted");
        bed.fixture.frame(vec![release(to)]).settle();
        assert_eq!(group_rect(&bed, 2), group_rect(&bed, 3), "the tab joined the group");

        let after = tab(&bed, 2);
        let mark = drop_tab(&mut bed, 3, Pos2::new(after.right() + 10.0, after.center().y));
        let DropMark::Line { from, .. } = mark else { panic!("a reorder marks its line only: {mark:?}") };
        assert!((from.x - after.right()).abs() <= SLACK, "after the last tab {after:?}: {from:?}");
    }
}

/// Panel 2 lays its content out in a grid, as a toolbar does; the others are panels with tabs.
#[derive(PlainData)]
struct Gridded;

impl PanelSpecs<usize> for Gridded {
    fn spec(&self, panel: &usize) -> PanelSpec {
        let spec = PanelSpec::new(format!("Panel {panel}"));
        if *panel == 2 { spec.grid(DockGrid::new(40.0, 32.0, 6)) } else { spec }
    }
}

/// With `DropMarks::Lines` a tool rail dropped at the layout's edge marks a line along that edge too, though its column
/// has a width of its own that the mark does not know.
#[trial]
fn a_dock_that_marks_lines_marks_the_edge_a_tool_rail_docks_at() {
    let rail = Node::dock(DockEdge::Start, vec![Column::new(vec![Group::new(vec![2], 0)]).with_steps(1)]);
    let root = Node::split(Axis::X, SplitSize::FixedFirst(120.0), rail, Node::tabs(vec![3], 0));
    let mut bed = bed_of(DropMarks::Lines, root, Gridded);
    let shown = |bed: &Bed| {
        let groups = bed.shown.borrow();
        (groups[&vec![2]], groups[&vec![3]])
    };
    let (rail, canvas) = shown(&bed);
    let (from, to) = (Pos2::new(rail.center().x, rail.top() + 4.0), Pos2::new(ROOM.x - 2.0, canvas.center().y));
    bed.fixture.frame(vec![moved(from)]).frame(vec![press(from)]);
    for step in 1..=4 {
        bed.fixture.frame(vec![moved(from.lerp(to, step as f32 / 4.0))]);
    }
    bed.fixture.frame(Vec::new());
    let mark = drag::mark(bed.fixture.ctx());
    let Some(DropMark::Slot { line: Some([top, foot]), .. }) = mark else { panic!("the edge is marked with a line: {mark:?}") };
    assert!((top.x - ROOM.x).abs() <= SLACK && top.x == foot.x, "along the layout's edge at {}: {top:?} {foot:?}", ROOM.x);
    assert!(foot.y - top.y >= canvas.height() - SLACK, "as tall as the layout {canvas:?}: {top:?} {foot:?}");
    bed.fixture.frame(vec![release(to)]).settle();
    let (rail, canvas) = shown(&bed);
    assert!(rail.left() >= canvas.right(), "the rail docked there: {rail:?}, canvas {canvas:?}");
}

/// With `DropMarks::Lines` a drop that floats the panel paints no mark; the panel's name still shows where it lands.
#[trial]
fn a_dock_that_marks_lines_paints_no_mark_for_a_float() {
    for marks in [DropMarks::Regions, DropMarks::Lines] {
        let mut bed = bed_marking(marks);
        let to = group_rect(&bed, 3).center();
        hold_tab_at(&mut bed, 2, to);
        // Held with the key that floats a panel.
        bed.fixture.hold(Modifiers::COMMAND);
        bed.fixture.frame(vec![moved(to)]).frame(vec![moved(to)]);
        let (area, line) = match drag::mark(bed.fixture.ctx()) {
            Some(DropMark::Region { area, line, .. }) if marks == DropMarks::Regions => (area, line),
            Some(DropMark::Slot { area, line, .. }) if marks == DropMarks::Lines => (area, line),
            mark => panic!("{marks:?}: the float's mark: {mark:?}"),
        };
        assert!(area.contains(to) && line.is_none(), "{marks:?}: the window lands under the pointer: {area:?} {line:?}");
        assert_eq!(washes(&mut bed, area) > 0, marks == DropMarks::Regions, "{marks:?}: only a region is painted");
        assert_eq!(frame_bands(&mut bed, area) > 0, marks == DropMarks::Regions, "{marks:?}: only a region has a frame");
        let named =
            bed.fixture.frame_shapes().iter().any(|shape| {
                matches!(shape, Shape::Text(text) if text.galley.text() == "Panel 2") && area.contains_rect(shape.visual_bounding_rect())
            });
        assert!(named, "{marks:?}: the panel's name shows where it lands");
    }
}
