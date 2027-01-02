//! A grid that does not fit asks its cells for their least in a room with no bound along x, which is open to the left in
//! a right-to-left layout. What reads that room there takes the same place as left to right, mirrored.

use craft_behavior::{Arrangement, ColumnWidth};
use craft_ui::contract::{
    Common, Component, ContainerProps, Cx, LiveRoom, MeasureCx, MemoView, Pages, Props as _, Role, Show as _, ShowContainer as _, Sizing,
};
use craft_ui::layout::{BodyLayout, Placed, arrange, measure_slot};
use craft_ui::runtime::env::{Direction, with_env};
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{Panel, PlainStyle};
use egui::{Rect, Response, Ui, Vec2, pos2, vec2};
use std::cell::Cell;

const SNAP: f32 = 1.0;
/// The width the first cell needs at least.
const WIDE: f32 = 140.0;
/// The width of the second cell: more than half of either room, so the grid asks both cells for their least.
const SECOND: f32 = 180.0;
/// A room too narrow for `WIDE` beside `SECOND`, but wide enough for the shown page beside it.
const NARROW: f32 = 280.0;
/// A room for `WIDE` beside `SECOND`.
const ROOMY: f32 = 340.0;
const LEFT: f32 = 20.0;
const FILLS: &[ColumnWidth] = &[ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];

/// A mark whose label shows after it, as a check box's does.
#[derive(Component)]
struct Mark {
    #[common]
    common: Common,
}

impl Component for Mark {
    const ROLE: Role = Role::GROUP;
    const LABELLED_AFTER: bool = true;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: MarkStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        vec2(WIDE - 50.0, 20.0)
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

fn labelled_mark(ui: &mut Ui) -> Rect {
    Mark { common: Common::new() }.label("Snap").id_salt("mark").show(ui).rect
}

/// Two pages: the shown one is narrow, the hidden one `WIDE`.
fn pages(ui: &mut Ui) -> Rect {
    Pages::new("pages", &[0_u8, 1], &0).show(ui, |ui, page| Block::new(vec2(if *page == 0 { 40.0 } else { WIDE }, 20.0)).show(ui).rect)
}

fn live_room() -> LiveRoom {
    LiveRoom::new("right-to-left least room")
}

fn live_content(ui: &mut Ui) {
    Block::new(vec2(WIDE, 20.0)).show(ui);
}

/// Children one after another from the room's left edge.
struct Line;

impl Arrangement for Line {
    fn place(&self, room: Rect, sizes: &[Vec2], out: &mut Vec<Rect>) -> Vec2 {
        let mut x = room.min.x;
        for size in sizes {
            out.push(Rect::from_min_size(pos2(x, room.min.y), *size));
            x += size.x;
        }
        vec2(x - room.min.x, 20.0)
    }
}

/// A container measured again in a room of a given size (`Proposal::Size`), at that room's place.
struct Refitted;

impl Arrangement for Refitted {
    fn place(&self, room: Rect, sizes: &[Vec2], out: &mut Vec<Rect>) -> Vec2 {
        self.place_fitting(room, sizes, &mut |at: usize, _: Vec2| sizes[at], out)
    }

    fn place_fitting(&self, room: Rect, sizes: &[Vec2], fit: &mut dyn FnMut(usize, Vec2) -> Vec2, out: &mut Vec<Rect>) -> Vec2 {
        let took = (0..sizes.len()).fold(Vec2::ZERO, |most, at| most.max(fit(at, vec2(WIDE, 40.0))));
        out.extend(sizes.iter().map(|_| Rect::from_min_size(room.min, took)));
        took
    }
}

/// The rects of the two cells of a grid of two filling columns in a room `width` wide: `first`, and a block of `SECOND`.
/// A cell asks for more than its share, so the grid measures both in unbounded room.
fn cells(direction: Direction, width: f32, first: &dyn Fn(&mut Ui) -> Rect) -> [Rect; 2] {
    let seen = Cell::new([Rect::NOTHING; 2]);
    Frames::new().idle(4, |ui| {
        in_region(ui, Rect::from_min_size(pos2(LEFT, 10.0), vec2(width, 400.0)), |ui| {
            with_env(
                ui,
                |o| o.direction = Some(direction),
                |ui| {
                    Panel::new().layout(BodyLayout::grid(FILLS)).sizing(Sizing::FillWidth).id_salt("grid").show(ui, |ui, _| {
                        let first = first(ui);
                        seen.set([first, Block::new(vec2(SECOND, 20.0)).show(ui).rect]);
                    });
                    let _ = live_room().show(ui, live_content);
                },
            );
        });
    });
    seen.get()
}

/// Checks that `first` lays the grid out right to left as the mirror of left to right in both rooms, and returns the
/// right-to-left cells in `NARROW` and in `ROOMY`.
fn assert_mirrored(what: &str, first: &dyn Fn(&mut Ui) -> Rect) -> [[Rect; 2]; 2] {
    [NARROW, ROOMY].map(|width| {
        let (ltr, rtl) = (cells(Direction::Ltr, width, first), cells(Direction::Rtl, width, first));
        let across = LEFT + LEFT + width;
        for (cell, (ltr, rtl)) in ltr.iter().zip(&rtl).enumerate() {
            // `f32::max` below drops a NaN.
            assert!(ltr.is_finite() && rtl.is_finite(), "{what}, room {width}, cell {cell}: {ltr:?} and {rtl:?} are finite");
            let mirrored = Rect::from_x_y_ranges(across - ltr.right()..=across - ltr.left(), ltr.y_range());
            let off = (rtl.min - mirrored.min).abs().max_elem().max((rtl.max - mirrored.max).abs().max_elem());
            assert!(off <= SNAP, "{what}, room {width}, cell {cell}: {rtl:?} right to left is not the mirror {mirrored:?} of left to right");
        }
        rtl
    })
}

/// Checks that the cells stack in `NARROW`, where their leasts do not fit, and share a row in `ROOMY`, where they do.
fn assert_fits_by_least(what: &str, [narrow, roomy]: [[Rect; 2]; 2]) {
    let [first, second] = narrow;
    assert!(second.top() >= first.bottom() - SNAP, "{what}: the second cell goes under the first: {first:?} {second:?}");
    let [first, second] = roomy;
    assert!(second.top() < first.bottom(), "{what}: the cells share a row: {first:?} {second:?}");
    let left = LEFT + ROOMY - second.right();
    assert!(left >= WIDE - SNAP, "{what}: the first column keeps its least beside the second: {first:?} {second:?}");
}

#[trial]
fn a_labelled_control_in_a_right_to_left_probe_measures_as_left_to_right() {
    assert_fits_by_least("in the cell", assert_mirrored("in the cell", &labelled_mark));
}

#[trial]
fn a_labelled_control_in_a_view_in_a_right_to_left_probe_measures_as_left_to_right() {
    fn view(_: &mut (), ui: &mut Ui) -> Rect {
        labelled_mark(ui)
    }
    let seen = assert_mirrored("in a view", &|ui| MemoView::new("mark", (), view).show(ui).expect("the cell is visible"));
    assert_fits_by_least("in a view", seen);
}

#[trial]
fn hidden_pages_in_a_right_to_left_probe_measure_as_left_to_right() {
    assert_mirrored("in the cell", &pages);
}

#[trial]
fn hidden_pages_in_a_view_in_a_right_to_left_probe_measure_as_left_to_right() {
    fn view(_: &mut (), ui: &mut Ui) -> Rect {
        pages(ui)
    }
    let seen = assert_mirrored("in a view", &|ui| MemoView::new("pages", (), view).show(ui).expect("the cell is visible"));
    assert_fits_by_least("in a view", seen);
}

#[trial]
fn a_live_room_in_a_right_to_left_probe_measures_as_left_to_right() {
    fn view(_: &mut (), ui: &mut Ui) -> Rect {
        live_room().reserve(ui, live_content)
    }
    let seen = assert_mirrored("a live room", &|ui| MemoView::new("live", (), view).show(ui).expect("the cell is visible"));
    assert_fits_by_least("a live room", seen);
}

#[trial]
fn a_measured_slot_in_a_right_to_left_probe_measures_as_left_to_right() {
    fn view(_: &mut (), ui: &mut Ui) -> Rect {
        let size = measure_slot(ui, 2.0 * WIDE, live_content);
        Block::new(size).show(ui).rect
    }
    let seen = assert_mirrored("a slot", &|ui| MemoView::new("slot", (), view).show(ui).expect("the cell is visible"));
    assert_fits_by_least("a slot", seen);
}

#[trial]
fn an_arrangement_in_a_right_to_left_probe_measures_as_left_to_right() {
    fn view(_: &mut (), ui: &mut Ui) -> Rect {
        arrange(ui, &Line, &mut [Placed::new("first", Block::new(vec2(WIDE - 40.0, 20.0))), Placed::new("second", Block::new(vec2(40.0, 20.0)))])
    }
    let seen = assert_mirrored("an arrangement", &|ui| MemoView::new("line", (), view).show(ui).expect("the cell is visible"));
    assert_fits_by_least("an arrangement", seen);
}

#[trial]
fn a_container_measured_at_a_size_in_a_right_to_left_probe_measures_as_left_to_right() {
    fn view(_: &mut (), ui: &mut Ui) -> Rect {
        let slab = Slab::new(ContainerProps::new());
        arrange(ui, &Refitted, &mut [Placed::container("slab", slab, |ui, _| live_content(ui))])
    }
    let seen = assert_mirrored("a refitted container", &|ui| MemoView::new("slab", (), view).show(ui).expect("the cell is visible"));
    assert_fits_by_least("a refitted container", seen);
}
