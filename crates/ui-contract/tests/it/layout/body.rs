//! `BodyLayout` under direction: the physical layouts, measured `Row` placement and the `Grid` cursor; a content-sized
//! column's held children, a spread row's room and the end region's line.

use craft_behavior::{ColumnKey, ColumnWidth, Insets, Metrics, Proposal, Sense};
use craft_ui::contract::{
    BodyCx, Common, Component, Container, ContainerProps, Cx, EndRegion, Gap, HeaderRegion, LeastWidth, MeasureCx, MemoProps, MemoView, Props as _,
    Role, Show as _, ShowContainer as _, Sizing,
};
use craft_ui::layout::{BodyLayout, RowAlign, ambient_width};
use craft_ui::runtime::env::{Direction, with_env};
use craft_ui::style::{ComponentStyle, StyleCx};
use craft_ui::testing::layout::{Block, body};
use craft_ui::testing::{Fixture, Frames, audit_replays, is_measuring, trial};
use craft_ui_test_kit::contract::{Panel, PlainStyle, Probe, Seen};
use egui::{Rect, Response, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Half a pixel at the scales the box runs.
const SLACK: f32 = 0.5;

const ITEM: Vec2 = Vec2::new(40.0, 10.0);

/// Runs `show` for five frames, in `direction` when given, and returns the last frame's region and rects.
fn lay_out(direction: Option<Direction>, show: impl Fn(&mut Ui) -> Vec<Rect>) -> (Rect, Vec<Rect>) {
    let mut frames = Frames::new();
    let region = Cell::new(Rect::NOTHING);
    let rects = RefCell::new(Vec::new());
    frames.idle(5, |ui| {
        region.set(ui.available_rect_before_wrap());
        *rects.borrow_mut() = match direction {
            Some(direction) => with_env(ui, |o| o.direction = Some(direction), &show),
            None => show(ui),
        };
    });
    (region.get(), rects.into_inner())
}

static COLUMNS: [ColumnWidth; 3] = [ColumnWidth::Fixed(100.0), ColumnWidth::Content, ColumnWidth::fill(1.0)];

/// Skeleton: `frames_state::grid_places_children_row_major_with_shared_column_widths`.
#[trial]
fn grid_places_children_row_major_with_shared_column_widths() {
    let grid = |long: bool| {
        move |ui: &mut Ui| {
            let wide = Vec2::new(if long { 150.0 } else { 40.0 }, 10.0);
            body(ui, "g", &BodyLayout::grid(&COLUMNS), &[ITEM, ITEM, ITEM, ITEM, wide, ITEM])
        }
    };
    let (_, ltr) = lay_out(None, grid(false));
    assert!((ltr[0].min.x - ltr[3].min.x).abs() < 1.0 && (ltr[2].min.x - ltr[5].min.x).abs() < 1.0, "a column keeps its x across rows");
    assert!(ltr[0].min.x < ltr[1].min.x && ltr[1].min.x < ltr[2].min.x, "columns run in reading order");
    assert!((ltr[1].min.x - ltr[0].min.x - 100.0).abs() < 1.0, "the Fixed column is the app's width");
    assert!(ltr[3].min.y >= ltr[0].max.y && (ltr[4].min.y - ltr[3].min.y).abs() < 1.0, "the second row lies under the first");
    let (_, long) = lay_out(None, grid(true));
    assert!(long[2].min.x > ltr[2].min.x + 100.0, "a Content column takes its widest child: {:?} -> {:?}", ltr[2], long[2]);
    let (region, rtl) = lay_out(Some(Direction::Rtl), grid(false));
    assert!(rtl[0].min.x > rtl[1].min.x && rtl[1].min.x > rtl[2].min.x, "under RTL the first column is on the right");
    assert!((rtl[0].max.x - region.max.x).abs() < 1.0);
}

static EVEN: [ColumnWidth; 6] = [ColumnWidth::Even; 6];

/// A content-sized panel holding a grid of six `Even` columns whose cells differ in width (a row of parameter cells
/// with captions of different lengths): the columns come out as wide as the widest cell, and the panel is wide enough
/// for all of them, so the last column is not cut.
#[trial]
fn even_columns_come_out_equal_and_a_content_sized_panel_holds_them_all() {
    const WIDTHS: [f32; 6] = [30.0, 80.0, 50.0, 120.0, 40.0, 60.0];
    let seen: Rc<[RefCell<Seen>; 6]> = Rc::new(Default::default());
    let window = Rc::new(Cell::new(Rect::NOTHING));
    let (shown_seen, shown_window) = (Rc::clone(&seen), Rc::clone(&window));
    let mut fixture = Fixture::new(move |ui| {
        let shown = Panel::new().id_salt("window").show(ui, |ui, _| {
            Panel::new().layout(BodyLayout::grid(&EVEN)).id_salt("grid").show(ui, |ui, _| {
                for (i, width) in WIDTHS.iter().enumerate() {
                    Probe::new(&shown_seen[i]).size(Vec2::new(*width, LINE)).id_salt(("cell", i)).show(ui);
                }
            });
        });
        shown_window.set(shown.output.rect);
    });
    fixture.room(Vec2::new(1200.0, 400.0)).settle();
    let cells: Vec<Rect> = seen.iter().map(|seen| seen.borrow().rect).collect();
    let (window, widest) = (window.get(), WIDTHS.iter().copied().fold(0.0, f32::max));
    let dump = format!("window {window:?}, cells {cells:?}");
    let steps: Vec<f32> = cells.windows(2).map(|pair| pair[1].min.x - pair[0].min.x).collect();
    assert!(steps.iter().all(|step| (step - steps[0]).abs() < SLACK), "the columns are as wide as each other: {dump}");
    assert!(steps[0] >= widest - SLACK, "each column is at least as wide as the widest cell: {dump}");
    assert!(window.max.x >= cells[5].min.x + widest - SLACK, "the panel holds the last column at the common width: {dump}");
    assert!(cells.iter().all(|cell| window.contains_rect(*cell)), "every cell is inside the panel: {dump}");
}

/// The length of the text a `Wrap` lays out, its longest word and its line height.
const TEXT: f32 = 240.0;
const WORD: f32 = 60.0;
const LINE: f32 = 20.0;

#[trial]
fn a_fill_before_a_wrapping_sibling_keeps_its_geometry_after_replay_and_resize() {
    let rects = Rc::new(Cell::new([Rect::NOTHING; 2]));
    let shown = Rc::clone(&rects);
    let mut fixture = Fixture::new(move |ui| {
        let (fill, wrap) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
        let measures = Measures::default();
        Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("row").show(ui, |ui, _| {
            Probe::new(&fill).size(Vec2::new(20.0, LINE)).sizing(Sizing::FillWidth).id_salt("fill").show(ui);
            Wrap::new(&wrap, &measures).id_salt("wrap").show(ui);
        });
        shown.set([fill.borrow().rect, wrap.borrow().rect]);
    });
    for width in [400.0, 240.0, 400.0] {
        fixture.room(Vec2::new(width, 400.0)).settle();
        let [fill, wrap] = rects.get();
        assert!(fill.width() > 0.0 && wrap.width() >= WORD - SLACK, "fill and wrap are visible: {fill:?}, {wrap:?}");
        assert!(fill.max.x <= wrap.min.x + SLACK, "wrap follows fill: {fill:?}, {wrap:?}");
        fixture.idle(3);
        let replayed = rects.get();
        assert_eq!([fill, wrap], replayed, "replay preserves the measured geometry");
    }
}

#[derive(Component)]
struct ConditionalDemand {
    #[common]
    common: Common,
}

impl Component for ConditionalDemand {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ConditionalDemandStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(if cx.proposal == Proposal::Min { 10.0 } else { 100.0 }, LINE)
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn a_nested_body_can_have_different_children_in_its_least_probe() {
    // By default (`RowUnitCount::Room`) a window too narrow for both lets the outer row probe the nested body's least.
    // Under `RowUnitCount::Asked` the window is too narrow for the nested body at the width it asks for (300 beside the
    // block's 180) and wide enough at its least (210): the outer row narrows it, so it runs in a bounded room too, and in
    // no room in the row's sweeps that count.
    for (count, width) in [(None, 200.0), (Some(craft_ui::layout::RowUnitCount::Asked), 420.0)] {
        let saw = Rc::new(RefCell::new(Vec::new()));
        let found = Rc::clone(&saw);
        let mut fixture = Fixture::new(move |ui| {
            Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("outer").show(ui, |ui, _| {
                Panel::new().layout(BodyLayout::row()).id_salt("nested").show(ui, |ui, _| {
                    ConditionalDemand { common: Common::new() }.id_salt("a").show(ui);
                    let width = ui.available_rect_before_wrap().width();
                    let unbounded = !width.is_finite();
                    if is_measuring(ui.ctx()) {
                        found.borrow_mut().push(width);
                    }
                    if unbounded {
                        Block::new(Vec2::new(200.0, LINE)).show(ui);
                    }
                });
                Block::new(Vec2::new(180.0, LINE)).show(ui);
            });
        });
        if let Some(count) = count {
            fixture.root_value(count);
        }
        fixture.room(Vec2::new(width, 300.0)).settle();
        assert!(!craft_ui::testing::shrink_least_runs(fixture.ctx()).is_empty(), "{count:?}: the outer row ran its least probe");
        let saw = saw.borrow();
        assert!(saw.iter().any(|width| width.is_finite()) && saw.iter().any(|width| !width.is_finite()), "{count:?}: observed {saw:?}");
    }
}

/// How many ideal measures a `Wrap` answered in measuring runs, without a room and in one.
#[derive(Default)]
struct Measures {
    unbounded: Cell<usize>,
    bounded: Cell<usize>,
}

/// A leaf laid out like a paragraph: in a room as wide as the room up to its text, a line for each width of it; with
/// no room on two lines; at its least as wide as its longest word.
#[derive(Component)]
struct Wrap<'a> {
    #[common]
    common: Common,
    seen: &'a RefCell<Seen>,
    measures: &'a Measures,
    marks: Option<f32>,
}

/// The column a `Wrap` with `marks` reports that width in where it breaks its text. It takes one more line where the
/// column has a width.
const MARKS: ColumnKey = ColumnKey::new("marks");

impl<'a> Wrap<'a> {
    fn new(seen: &'a RefCell<Seen>, measures: &'a Measures) -> Self {
        Wrap { common: Common::new(), seen, measures, marks: None }
    }
}

impl Component for Wrap<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: WrapStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if cx.proposal == Proposal::Min {
            return Vec2::new(WORD, LINE);
        }
        if is_measuring(cx.ui.ctx()) {
            let count = if cx.room.is_some() { &self.measures.bounded } else { &self.measures.unbounded };
            count.set(count.get() + 1);
        }
        match cx.room {
            Some(room) => {
                let width = room.clamp(WORD, TEXT);
                let column = self.marks.filter(|_| width < TEXT).and_then(|marks| ambient_width(cx.ui.ctx(), &MARKS, marks));
                let marked = if column.is_some_and(|column| column > 0.0) { 1.0 } else { 0.0 };
                Vec2::new(width, LINE * ((TEXT / width).ceil() + marked))
            }
            None => Vec2::new(TEXT / 2.0, 2.0 * LINE),
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.seen.borrow_mut().rect = cx.rect;
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A content-sized column holding a fill-width `Wrap` over a probe `sibling` wide: the column's rect, the wrap's and
/// the probe's, and the wrap's ideal measures in measuring runs without a room and in one.
fn held_in_column(sibling: f32) -> ([Rect; 3], (usize, usize)) {
    let (wrap, probe) = (Rc::new(RefCell::new(Seen::default())), Rc::new(RefCell::new(Seen::default())));
    let (measures, column) = (Rc::new(Measures::default()), Rc::new(Cell::new(Rect::NOTHING)));
    let (shown_wrap, shown_probe) = (Rc::clone(&wrap), Rc::clone(&probe));
    let (counted, shown_column) = (Rc::clone(&measures), Rc::clone(&column));
    let mut fixture = Fixture::new(move |ui| {
        let shown = Panel::new().id_salt("column").show(ui, |ui, _| {
            Wrap::new(&shown_wrap, &counted).sizing(Sizing::FillWidth).id_salt("wrap").show(ui);
            Probe::new(&shown_probe).size(Vec2::new(sibling, LINE)).id_salt("sibling").show(ui);
        });
        shown_column.set(shown.output.rect);
    });
    fixture.room(Vec2::splat(400.0)).settle();
    let rects = [column.get(), wrap.borrow().rect, probe.borrow().rect];
    (rects, (measures.unbounded.get(), measures.bounded.get()))
}

#[trial]
fn a_held_fill_width_child_measures_again_only_when_a_sibling_widens_the_column() {
    let ([column, wrap, sibling], (unbounded, bounded)) = held_in_column(320.0);
    let dump = format!("column {column:?}, wrap {wrap:?}, sibling {sibling:?}");
    assert!((wrap.width() - sibling.width()).abs() < SLACK, "the held child shows across the column: {dump}");
    assert!((column.bottom() - sibling.bottom()).abs() < SLACK, "a blank band under the held child: {dump}");
    let again = "the wider sibling: each measuring run measures the held child once more, at the column";
    assert!(bounded >= 1 && bounded == unbounded, "{again}: {unbounded} and {bounded}");
    let ([column, narrow, sibling], (unbounded, bounded)) = held_in_column(80.0);
    let dump = format!("column {column:?}, wrap {narrow:?}, sibling {sibling:?}");
    assert!(narrow.height() > wrap.height() + SLACK, "the held child's height follows the column's width: {dump} against {wrap:?}");
    assert!((column.bottom() - sibling.bottom()).abs() < SLACK, "a blank band under the held child: {dump}");
    assert!(unbounded >= 1 && bounded == 0, "the narrower sibling: the held child measured again: {unbounded} and {bounded}");
}

/// The rows of a content-sized grid of two equal fill columns take their heights at the width the grid shows at: the
/// first column's `Wrap` breaks its text at its share of the two columns' widths, and stays on one line where a block
/// outside the cells, the container's least width, a caption, or a header makes room for it. With an end region that
/// follows the body, spare header width lies past the end region and the text still wraps. The next row starts one gap
/// under the text.
#[trial]
fn the_rows_of_a_content_sized_grid_are_measured_at_the_width_it_shows_at() {
    use craft_ui::contract::{FieldLayout, SideLabel};

    static HALVES: [ColumnWidth; 2] = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
    // Wide enough for each half to hold the text on one line.
    const WIDE: u16 = 600;
    let wide = Vec2::new(f32::from(WIDE), LINE);
    for (what, block, least, header, caption, end_region, lines) in [
        ("the cells", false, 0, false, false, None, 2.0),
        ("a block outside the cells", true, 0, false, false, None, 1.0),
        ("a least width", false, WIDE, false, false, None, 1.0),
        ("a wide header", false, 0, true, false, None, 1.0),
        ("a wide caption", false, 0, false, true, None, 1.0),
        ("a wide header across an end region", false, 0, true, false, Some(EndRegion::new().after_body(true)), 2.0),
    ] {
        let wrap = Rc::new(RefCell::new(Seen::default()));
        let rest: Rc<[RefCell<Seen>; 5]> = Rc::new(Default::default());
        let (shown_wrap, shown_rest) = (Rc::clone(&wrap), Rc::clone(&rest));
        let mut fixture = Fixture::new(move |ui| {
            let (measures, end) = (Measures::default(), RefCell::new(Seen::default()));
            let props = ContainerProps::new().layout(BodyLayout::grid(&HALVES)).least_width(LeastWidth::Points(least));
            let props = if header { props.header(HeaderRegion::new()) } else { props };
            let props = if let Some(end) = end_region { props.end(end) } else { props };
            let props = if caption { props.label(SideLabel::new().layout(FieldLayout::Above)) } else { props };
            let grid = Ended { common: Common::new(), props, end: &end, header: wide }.id_salt("grid");
            let grid = if caption { grid.label("Wide caption ".repeat(12)) } else { grid };
            grid.show(ui, |ui, _| {
                Wrap::new(&shown_wrap, &measures).id_salt("wrap").show(ui);
                for (at, seen) in shown_rest.iter().enumerate() {
                    Probe::new(seen).size(Vec2::new(20.0, LINE)).id_salt(("cell", at)).show(ui);
                }
                if block {
                    ui.allocate_space(wide);
                }
            });
        });
        fixture.room(Vec2::new(800.0, 400.0)).settle();
        let wrap = wrap.borrow().rect;
        // The probes after the wrap: one beside it, then two in each of the next two rows.
        let [_, second, _, third, _] = [0, 1, 2, 3, 4].map(|at| rest[at].borrow().rect);
        let dump = format!("{what}: wrap {wrap:?}, rows {second:?} and {third:?}");
        assert!((wrap.height() - lines * LINE).abs() < SLACK, "the text takes {lines} lines: {dump}");
        assert!((second.top() - wrap.bottom() - (third.top() - second.bottom())).abs() < SLACK, "one gap under each row: {dump}");
    }
}

/// A striped grid keeps its cells clear of the ends of its bands, so its rows are measured less that room at every least
/// width its container shows it at: a text that breaks there has the height of its two lines.
#[trial]
fn the_rows_of_a_striped_grid_are_measured_inside_its_bands() {
    static HALVES: [ColumnWidth; 2] = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
    let mut lines = Vec::new();
    // From halves too narrow for the text to halves that hold it.
    for least in (0..=20).map(|step| (2.0 * TEXT) as u16 + 4 * step) {
        let wrap = Rc::new(RefCell::new(Seen::default()));
        let rest: Rc<[RefCell<Seen>; 5]> = Rc::new(Default::default());
        let (shown_wrap, shown_rest) = (Rc::clone(&wrap), Rc::clone(&rest));
        let mut fixture = Fixture::new(move |ui| {
            let (measures, end) = (Measures::default(), RefCell::new(Seen::default()));
            let props = ContainerProps::new().layout(BodyLayout::grid(&HALVES).striped(true)).least_width(LeastWidth::Points(least));
            Ended { common: Common::new(), props, end: &end, header: Vec2::ZERO }.id_salt("grid").show(ui, |ui, _| {
                Wrap::new(&shown_wrap, &measures).id_salt("wrap").show(ui);
                for (at, seen) in shown_rest.iter().enumerate() {
                    Probe::new(seen).size(Vec2::new(20.0, LINE)).id_salt(("cell", at)).show(ui);
                }
            });
        });
        fixture.room(Vec2::new(800.0, 400.0)).settle();
        let wrap = wrap.borrow().rect;
        // The probes of the second and third rows.
        let [second, third] = [1, 3].map(|at| rest[at].borrow().rect);
        let dump = format!("{least}: wrap {wrap:?}, rows {second:?} and {third:?}");
        let taken = if wrap.width() < TEXT { 2.0 } else { 1.0 };
        assert!((wrap.height() - taken * LINE).abs() < SLACK, "the text takes {taken} lines: {dump}");
        assert!((second.top() - wrap.bottom() - (third.top() - second.bottom())).abs() < SLACK, "one gap under each row: {dump}");
        lines.push(taken);
    }
    assert!(lines.contains(&1.0) && lines.contains(&2.0), "the text breaks at the narrow widths only: {lines:?}");
}

/// A cell discovers a wider shared column only at the final grid width. The preceding cell takes its height from
/// that column too, so the next row starts below it.
#[trial]
fn the_narrow_grid_sweep_settles_its_column_groups() {
    // The second column's texts take more than the quarter of the width the column shows at, and break there.
    static QUARTER: [ColumnWidth; 2] = [ColumnWidth::fill(3.0), ColumnWidth::fill(1.0)];
    let seen: Rc<[RefCell<Seen>; 2]> = Rc::new(Default::default());
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let (wide, measures) = ([0, 1].map(|_| RefCell::new(Seen::default())), Measures::default());
        Panel::new().layout(BodyLayout::grid(&QUARTER)).id_salt("grid").show(ui, |ui, _| {
            for (row, marks) in [0.0, 20.0].into_iter().enumerate() {
                Wrap::new(&wide[row], &measures).id_salt(("wide", row)).show(ui);
                Wrap { marks: Some(marks), ..Wrap::new(&shown[row], &measures) }.id_salt(("narrow", row)).show(ui);
            }
        });
    });
    fixture.room(Vec2::new(800.0, 400.0)).settle();
    let [first, second] = seen.each_ref().map(|seen| seen.borrow().rect);
    assert!((first.height() - second.height()).abs() < SLACK, "the first cell reads the wider column: {first:?}, {second:?}");
    assert!(first.height() > 2.0 * LINE + SLACK, "both cells break their text and take the column's line: {first:?}");
    assert!(second.top() >= first.bottom() - SLACK, "the next row starts below the taller cell: {first:?}, {second:?}");
}

/// A column narrower than its text holds both lines the text breaks into. The column is less than half a point short
/// when two equal fill columns share a grid sized from its content, or when a content column leaves its neighbor just
/// under the text width in a grid given its width. The neighbor can be a fill or content column. A content-sized grid
/// with one column of no weight keeps that column at its declared least. It probes for least widths when the declared
/// least is half the text's width and skips the probe when it is less than half a point short.
#[trial]
fn a_column_a_little_narrower_than_its_text_holds_every_line() {
    static HALVES: [ColumnWidth; 2] = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
    static FILL_AND_CONTENT: [ColumnWidth; 2] = [ColumnWidth::fill(1.0), ColumnWidth::Content];
    static CONTENTS: [ColumnWidth; 2] = [ColumnWidth::Content, ColumnWidth::Content];
    static LEAST: [ColumnWidth; 1] = [ColumnWidth::fill_at_least(0.0, TEXT / 2.0).giving_way()];
    static NEAR_LEAST: [ColumnWidth; 1] = [ColumnWidth::fill_at_least(0.0, TEXT - SHORT).giving_way()];
    // The width shortfall in points on the 1/32-point UI grid.
    const SHORT: f32 = 0.3125;
    const BESIDE: f32 = 100.0;
    let cases = [
        ("equal fill columns sized from their content", &HALVES[..], TEXT - 2.0 * SHORT, None, false),
        ("fill and content columns given their width", &FILL_AND_CONTENT[..], BESIDE, Some(TEXT - SHORT + BESIDE), false),
        ("two content columns given their width", &CONTENTS[..], BESIDE, Some(TEXT - SHORT + BESIDE), false),
        ("one column of no weight at half the text width", &LEAST[..], WORD, None, true),
        ("one column of no weight just under the text width", &NEAR_LEAST[..], WORD, None, false),
    ];
    for (what, columns, beside, given, expected_probed) in cases {
        let grid_id = egui::Id::unique("grid");
        let seen: Rc<[RefCell<Seen>; 3]> = Rc::new(Default::default());
        let shown = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let (measures, end) = (Measures::default(), RefCell::new(Seen::default()));
            let props = ContainerProps::new().layout(BodyLayout::grid(columns)).body_gap(Gap::None);
            let grid = Ended { common: Common::new(), props, end: &end, header: Vec2::ZERO }.id(grid_id);
            let cells = |ui: &mut Ui, _: &mut BodyCx<'_>| {
                Wrap::new(&shown[0], &measures).show(ui);
                if columns.len() > 1 {
                    Probe::new(&shown[1]).size(Vec2::new(beside, LINE)).show(ui);
                }
                Probe::new(&shown[2]).size(Vec2::new(WORD, LINE)).show(ui);
            };
            match given {
                Some(width) => {
                    let room = Rect::from_min_size(ui.available_rect_before_wrap().min, Vec2::new(width, 300.0));
                    grid.sizing(Sizing::FillWidth).show_at(ui, room, cells);
                }
                None => {
                    grid.show(ui, cells);
                }
            }
        });
        fixture.room(Vec2::new(800.0, 400.0)).settle();
        let layout = craft_ui::runtime::memory::sub(grid_id, "layout");
        let probed = craft_ui::testing::shrink_least_runs(fixture.ctx()).iter().any(|(id, _)| *id == layout);
        assert_eq!(probed, expected_probed, "{what}: least-width probe");
        let [wrap, _, under] = seen.each_ref().map(|seen| seen.borrow().rect);
        let dump = format!("{what}: wrap {wrap:?}, under {under:?}");
        assert!((wrap.height() - 2.0 * LINE).abs() < SLACK, "the text takes two lines: {dump}");
        assert!((under.top() - wrap.bottom()).abs() < SLACK, "the next row starts under the second line: {dump}");
    }
}

/// Two rows of a grid of `columns` in a room `room` wide: a block `beside` wide, then in the first row a panel that is
/// four lines high where `MARKS` has a width, and in the second a text that reports a width there only where it breaks.
/// Returns the rects of the panel's content and of the text.
fn marked_rows(columns: &'static [ColumnWidth], room: f32, beside: f32) -> [Rect; 2] {
    let seen: Rc<[RefCell<Seen>; 2]> = Rc::new(Default::default());
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let measures = Measures::default();
        Panel::new().layout(BodyLayout::grid(columns)).id_salt("grid").show(ui, |ui, _| {
            Block::new(Vec2::new(beside, LINE)).id_salt("first").show(ui);
            Panel::new().id_salt("marked").show(ui, |ui, _| {
                let marked = ambient_width(ui.ctx(), &MARKS, 0.0).is_some_and(|width| width > 0.0);
                Probe::new(&shown[0]).size(Vec2::new(20.0, if marked { 4.0 * LINE } else { LINE })).id_salt("lines").show(ui);
            });
            Block::new(Vec2::new(beside, LINE)).id_salt("second").show(ui);
            Wrap { marks: Some(20.0), ..Wrap::new(&shown[1], &measures) }.id_salt("text").show(ui);
        });
    });
    fixture.room(Vec2::new(room, 400.0)).settle();
    seen.each_ref().map(|seen| seen.borrow().rect)
}

/// A row is as tall as a cell shows at the final width of the column it shares, when a later cell widens that column
/// only in a sweep after the first: the sweep at the shares of a content-sized grid of fill columns, where a record of
/// the first sweep would serve the cell, or the sweep that keeps two content columns at their least. In the stacked
/// case the text already breaks in the first sweep, and the sweep of the stacked cells settles its own column.
#[trial]
fn a_grid_row_holds_a_cell_that_reads_a_column_a_later_sweep_widens() {
    static QUARTER: [ColumnWidth; 2] = [ColumnWidth::fill(3.0), ColumnWidth::fill(1.0)];
    static CONTENTS: [ColumnWidth; 2] = [ColumnWidth::Content, ColumnWidth::Content];
    for (what, columns, room, beside) in [
        ("fill columns at their shares", &QUARTER, 800.0, TEXT),
        ("content columns at their least", &CONTENTS, 400.0, 300.0),
        ("stacked content columns", &CONTENTS, 200.0, 180.0),
    ] {
        let [marked, text] = marked_rows(columns, room, beside);
        let dump = format!("{what}: marked {marked:?}, text {text:?}");
        assert!(text.height() > 2.0 * LINE + SLACK, "the text breaks and widens the column: {dump}");
        assert!((marked.height() - 4.0 * LINE).abs() < SLACK, "the cell above reads the wider column: {dump}");
        assert!(text.top() >= marked.bottom() - SLACK, "the text starts below the cell above: {dump}");
    }
}

/// A picture from `least` up to `MOST_PICTURE` wide: square (`picture_size`), or a band of its own height
/// (`picture_width`), with `PICTURE_PAD` of padding at each side.
#[derive(Component)]
struct Picture<'a> {
    #[common]
    common: Common,
    least: f32,
    square: bool,
    seen: &'a RefCell<Seen>,
    measures: &'a Measures,
}

/// The widest a `Picture` takes.
const MOST_PICTURE: f32 = 1000.0;

/// A `Picture`'s padding at each side.
const PICTURE_PAD: f32 = 20.0;

/// A style padded `PICTURE_PAD` at each side.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
struct PaddedStyle {
    #[style(metrics)]
    metrics: Metrics,
}

impl Component for Picture<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PaddedStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: PictureStyleKey) -> PaddedStyle {
        PaddedStyle { metrics: Metrics::new().padding(Insets::new(PICTURE_PAD, PICTURE_PAD, 0.0, 0.0)) }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if cx.proposal == Proposal::Ideal && is_measuring(cx.ui.ctx()) {
            let count = if cx.room.is_some() { &self.measures.bounded } else { &self.measures.unbounded };
            count.set(count.get() + 1);
        }
        match self.square {
            true => cx.picture_size(self.least, MOST_PICTURE, |width| width),
            false => Vec2::new(cx.picture_width(self.least, MOST_PICTURE), LINE),
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.seen.borrow_mut().rect = cx.rect;
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The picture a column trial shows: its least width and whether it is square.
#[derive(Clone, Copy)]
struct Shown {
    least: f32,
    square: bool,
}

impl Shown {
    const fn square(least: f32) -> Self {
        Shown { least, square: true }
    }
}

/// What a content-sized column shows with a picture (none when `None`), a `Wrap` and a probe under them `sibling`
/// wide: the column's rect, the picture's and the probe's, the picture's ideal measures in measuring runs without a
/// room and in one, and the wrap's.
struct PictureColumn {
    rects: [Rect; 3],
    picture: (usize, usize),
    wrap: (usize, usize),
}

fn picture_in_column(picture: Option<Shown>, sibling: f32) -> PictureColumn {
    let (seen, under, wrap) =
        (Rc::new(RefCell::new(Seen::default())), Rc::new(RefCell::new(Seen::default())), Rc::new(RefCell::new(Seen::default())));
    let (pictures, wraps, column) = (Rc::new(Measures::default()), Rc::new(Measures::default()), Rc::new(Cell::new(Rect::NOTHING)));
    let (shown_picture, shown_under, shown_wrap) = (Rc::clone(&seen), Rc::clone(&under), Rc::clone(&wrap));
    let (counted_pictures, counted_wraps, shown_column) = (Rc::clone(&pictures), Rc::clone(&wraps), Rc::clone(&column));
    let mut fixture = Fixture::new(move |ui| {
        let shown = Panel::new().id_salt("column").show(ui, |ui, _| {
            if let Some(Shown { least, square }) = picture {
                let picture = Picture { common: Common::new(), least, square, seen: &shown_picture, measures: &counted_pictures };
                picture.id_salt("picture").show(ui);
            }
            Wrap::new(&shown_wrap, &counted_wraps).id_salt("wrap").show(ui);
            Probe::new(&shown_under).size(Vec2::new(sibling, LINE)).id_salt("under").show(ui);
        });
        shown_column.set(shown.output.rect);
    });
    fixture.room(Vec2::splat(800.0)).settle();
    let rects = [column.get(), seen.borrow().rect, under.borrow().rect];
    PictureColumn { rects, picture: (pictures.unbounded.get(), pictures.bounded.get()), wrap: (wraps.unbounded.get(), wraps.bounded.get()) }
}

// A square picture in a content-sized column takes no width of its own there; the column settles on its siblings'
// width and the picture shows across it, as tall as wide, with what follows it laid out below the shown square.
#[trial]
fn a_square_picture_in_a_content_column_pushes_what_follows_below_its_shown_size() {
    let PictureColumn { rects: [column, picture, under], .. } = picture_in_column(Some(Shown::square(60.0)), 300.0);
    let dump = format!("column {column:?}, picture {picture:?}, under {under:?}");
    assert!(picture.width() > 60.0 + 2.0 * PICTURE_PAD + SLACK, "the picture shows wider than its least, across the column: {dump}");
    assert!((picture.width() - 2.0 * PICTURE_PAD - picture.height()).abs() < SLACK, "a square picture's content is as tall as it shows wide: {dump}");
    assert!(under.top() >= picture.bottom() - SLACK, "what follows lies below the shown picture: {dump}");
    assert!(column.bottom() >= under.bottom() - SLACK, "the column holds everything it shows: {dump}");
}

// Count trial: a column whose square picture took its least sweeps again once at its settled width; a column without
// a picture, whose square picture is its widest child (padding included), or whose picture is a band of its own
// height, sweeps once.
#[trial]
fn a_content_column_sweeps_again_only_for_a_square_picture_narrower_than_it() {
    let none = picture_in_column(None, 300.0);
    let narrow = picture_in_column(Some(Shown::square(60.0)), 300.0);
    assert!(none.wrap.0 >= 1 && none.wrap.1 == 0, "no picture: the column sweeps its children: {:?}", none.wrap);
    let (unbounded, bounded) = narrow.picture;
    assert!(
        bounded >= 1 && bounded == unbounded,
        "a narrower square picture measures once more per measuring run, at the column: {unbounded} and {bounded}"
    );
    let once = [
        ("a square picture wider than the column", Shown::square(400.0)),
        ("a square picture as wide as the column with its padding", Shown::square(300.0 - 2.0 * PICTURE_PAD)),
        ("a band picture", Shown { least: 60.0, square: false }),
    ];
    for (what, shown) in once {
        let column = picture_in_column(Some(shown), 300.0);
        assert_eq!(column.wrap, none.wrap, "{what} adds no sweep");
        assert!(column.picture.0 >= 1 && column.picture.1 == 0, "{what} keeps its first measure: {:?}", column.picture);
    }
}

/// The window's region and the rect of a `Picture` of `least` shown straight in a window `room` wide.
fn picture_in_room(least: f32, square: bool, room: f32) -> (Rect, Rect) {
    let (seen, region) = (Rc::new(RefCell::new(Seen::default())), Rc::new(Cell::new(Rect::NOTHING)));
    let (shown, shown_region) = (Rc::clone(&seen), Rc::clone(&region));
    let measures = Rc::new(Measures::default());
    let mut fixture = Fixture::new(move |ui| {
        shown_region.set(ui.available_rect_before_wrap());
        Picture { common: Common::new(), least, square, seen: &shown, measures: &measures }.id_salt("picture").show(ui);
    });
    fixture.room(Vec2::new(room, 800.0)).settle();
    let picture = seen.borrow().rect;
    (region.get(), picture)
}

// A picture offered less room than its least (a panel at its narrowest) takes that room and stays inside it; offered
// more, it shows across the room.
#[trial]
fn a_picture_offered_less_room_than_its_least_stays_inside_it() {
    for square in [false, true] {
        let (region, narrow) = picture_in_room(400.0, square, 300.0);
        let dump = format!("square {square}, region {region:?}, picture {narrow:?}");
        assert!(narrow.right() <= region.right() + SLACK, "the picture stays inside the room it is offered: {dump}");
        assert!(narrow.width() > 2.0 * PICTURE_PAD + SLACK, "the picture still shows: {dump}");
        if square {
            assert!((narrow.width() - 2.0 * PICTURE_PAD - narrow.height()).abs() < SLACK, "a square picture stays square: {dump}");
        }
        let (region, wide) = picture_in_room(400.0, square, 700.0);
        assert!(wide.width() > 400.0 + 2.0 * PICTURE_PAD + SLACK, "offered more than its least, it shows across the room: {wide:?} in {region:?}");
    }
}

// A `Stack` unit of a row given its width holds a square picture above a wider block: the picture shows across the
// unit, as tall as wide, and what follows the row lies below the shown picture.
#[trial]
fn a_square_picture_in_a_stack_unit_of_a_row_pushes_what_follows_below_it() {
    let (seen, under) = (Rc::new(RefCell::new(Seen::default())), Rc::new(RefCell::new(Seen::default())));
    let (shown_picture, shown_under) = (Rc::clone(&seen), Rc::clone(&under));
    let measures = Rc::new(Measures::default());
    let mut fixture = Fixture::new(move |ui| {
        Panel::new().sizing(Sizing::FillWidth).id_salt("outer").show(ui, |ui, _| {
            Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("row").show(ui, |ui, _| {
                Block::new(Vec2::new(80.0, LINE)).show(ui);
                Panel::new().id_salt("unit").show(ui, |ui, _| {
                    let picture = Picture { common: Common::new(), least: 60.0, square: true, seen: &shown_picture, measures: &measures };
                    picture.id_salt("picture").show(ui);
                    Block::new(Vec2::new(300.0, LINE)).show(ui);
                });
            });
            Probe::new(&shown_under).size(Vec2::new(40.0, LINE)).id_salt("under").show(ui);
        });
    });
    fixture.room(Vec2::new(600.0, 800.0)).settle();
    let (picture, under) = (seen.borrow().rect, under.borrow().rect);
    let dump = format!("picture {picture:?}, under {under:?}");
    assert!(picture.width() > 60.0 + 2.0 * PICTURE_PAD + SLACK, "the picture shows wider than its least, across the unit: {dump}");
    assert!((picture.width() - 2.0 * PICTURE_PAD - picture.height()).abs() < SLACK, "a square picture's content is as tall as it shows wide: {dump}");
    assert!(under.top() >= picture.bottom() - SLACK, "what follows the row lies below the shown picture: {dump}");
}

#[trial]
fn nested_content_columns_bound_the_picture_sweeps() {
    fn nested(ui: &mut Ui, depth: usize, sweeps: &Cell<usize>, seen: &Rc<RefCell<Seen>>, measures: &Measures) {
        Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt(depth).show(ui, |ui, _| {
            Block::new(Vec2::new(8.0, LINE)).show(ui);
            Panel::new().id_salt("unit").show(ui, |ui, _| {
                let local = RefCell::new(Seen::default());
                let picture = Picture { common: Common::new(), least: 60.0, square: true, seen: if depth == 1 { seen } else { &local }, measures };
                picture.id_salt("picture").show(ui);
                Block::new(Vec2::new(300.0, LINE)).show(ui);
                if depth > 1 {
                    nested(ui, depth - 1, sweeps, seen, measures);
                } else if is_measuring(ui.ctx()) {
                    sweeps.set(sweeps.get() + 1);
                }
            });
        });
    }

    let count = |depth| {
        let sweeps = Rc::new(Cell::new(0));
        let picture = Rc::new(RefCell::new(Seen::default()));
        let under = Rc::new(RefCell::new(Seen::default()));
        let (counted, shown, below) = (Rc::clone(&sweeps), Rc::clone(&picture), Rc::clone(&under));
        let measures = Measures::default();
        let mut fixture = Fixture::new(move |ui| {
            Panel::new().sizing(Sizing::FillWidth).id_salt("outer").show(ui, |ui, _| {
                nested(ui, depth, &counted, &shown, &measures);
                Probe::new(&below).size(Vec2::new(40.0, LINE)).id_salt("under").show(ui);
            });
        });
        fixture.room(Vec2::new(600.0, 2400.0)).settle();
        assert!(under.borrow().rect.top() >= picture.borrow().rect.bottom() - SLACK, "depth {depth}");
        sweeps.get()
    };

    let shallow = count(3);
    let deep = count(6);
    assert!(shallow > 0 && deep <= shallow * 3, "three rows swept {shallow} times, six rows swept {deep} times");
}

#[trial]
fn a_space_between_child_leaves_room_for_the_siblings_after_it() {
    let (first, last) = (Rc::new(RefCell::new(Seen::default())), Rc::new(RefCell::new(Seen::default())));
    let rects = Rc::new(Cell::new([Rect::NOTHING; 2]));
    let (shown_first, shown_last, shown) = (Rc::clone(&first), Rc::clone(&last), Rc::clone(&rects));
    let mut fixture = Fixture::new(move |ui| {
        let measures = Measures::default();
        let row = BodyLayout::row().align(RowAlign::SpaceBetween);
        let spread = Panel::new().layout(row).sizing(Sizing::FillWidth).id_salt("spread").show(ui, |ui, _| {
            Wrap::new(&shown_first, &measures).id_salt("wrap").show(ui);
            // A wrapping row of three blocks: its least is one block's.
            let wrapped = Panel::new().layout(BodyLayout::row().wrap(true)).id_salt("wrapped").show(ui, |ui, _| {
                for _ in 0..3 {
                    Block::new(Vec2::new(50.0, LINE)).show(ui);
                }
            });
            Probe::new(&shown_last).id_salt("last").show(ui);
            wrapped.output.rect
        });
        shown.set([spread.output.rect, spread.inner.unwrap_or(Rect::NOTHING)]);
    });
    fixture.room(Vec2::new(200.0, 400.0)).settle();
    let ([row, wrapped], first, last) = (rects.get(), first.borrow().rect, last.borrow().rect);
    let dump = format!("row {row:?}, first {first:?}, wrapped {wrapped:?}, last {last:?}");
    assert!(last.max.x <= row.max.x + SLACK, "the last child ends past the row: {dump}");
    assert!(first.max.x <= wrapped.min.x + SLACK && wrapped.max.x <= last.min.x + SLACK, "the children overlap: {dump}");
    assert!(first.width() >= WORD - SLACK, "the wrapping row asked for its one-line width as its least: {dump}");
}

/// The children of a wrapping `Row` stand on the line they wrap onto: one-line children sit at the middle of their
/// line, a child of more than one line at its top, and each line is as tall as its tallest child, also in the frames
/// that reuse the row's measurement. The row is sized from its content, so its real run is narrower than its
/// measuring run's room.
#[trial]
fn a_wrapping_row_sets_its_children_on_the_middle_of_their_line() {
    const SIZES: [Vec2; 5] = [ITEM, Vec2::new(40.0, 30.0), ITEM, Vec2::new(40.0, 40.0), ITEM];
    let seen: Rc<[RefCell<Seen>; 7]> = Rc::new(Default::default());
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        Panel::new().layout(BodyLayout::row().wrap(true)).id_salt("wrapping").show(ui, |ui, _| {
            for (i, size) in SIZES.iter().take(3).enumerate() {
                Probe::new(&shown[i]).size(*size).id_salt(i).show(ui);
            }
            // A column of two lines: it starts the second line.
            Panel::new().layout(BodyLayout::Stack).id_salt("column").show(ui, |ui, _| {
                Probe::new(&shown[5]).size(ITEM).id_salt("upper").show(ui);
                Probe::new(&shown[6]).size(ITEM).id_salt("lower").show(ui);
            });
            for (i, size) in SIZES.iter().enumerate().skip(3) {
                Probe::new(&shown[i]).size(*size).id_salt(i).show(ui);
            }
        });
    });
    fixture.room(Vec2::new(150.0, 400.0)).settle();
    let rects = || seen.each_ref().map(|seen| seen.borrow().rect);
    let settled = rects();
    let [first, tall, third, taller, last, upper, lower] = settled;
    let dump = format!("{settled:?}");
    assert!(
        (first.center().y - tall.center().y).abs() < SLACK && (third.center().y - tall.center().y).abs() < SLACK,
        "the first line's one-line children share its middle: {dump}"
    );
    assert!(upper.min.x < tall.min.x && upper.top() >= tall.bottom() - SLACK, "the column wraps onto the second line: {dump}");
    assert!((upper.top() - taller.top()).abs() < SLACK && lower.bottom() < taller.bottom(), "the column sits at the top of its line: {dump}");
    assert!((last.center().y - taller.center().y).abs() < SLACK, "the second line's one-line children share its middle: {dump}");
    assert!(upper.top() - tall.bottom() < ITEM.y, "the first line is as tall as its tallest child: {dump}");
    fixture.idle(3);
    assert_eq!(rects(), settled, "the frames that reuse the measurement set the children on the same lines");
}

/// A container whose body is the caller's closure, with a fixed-size header and an end region that records into `end`
/// when those regions are enabled.
#[derive(Component)]
#[component(container)]
struct Ended<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    end: &'a RefCell<Seen>,
    header: Vec2,
}

impl Component for Ended<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: EndedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Ended<'_> {
    fn header(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        ui.allocate_space(self.header);
    }

    fn end(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        Probe::new(self.end).id_salt("end").show(ui);
    }
}

#[trial]
fn the_end_region_shares_the_members_line() {
    let (member, end) = (Rc::new(RefCell::new(Seen::default())), Rc::new(RefCell::new(Seen::default())));
    let (shown_member, shown_end) = (Rc::clone(&member), Rc::clone(&end));
    let mut fixture = Fixture::new(move |ui| {
        let (first, second) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
        let props = ContainerProps::new().layout(BodyLayout::row()).end(EndRegion::new());
        Ended { common: Common::new(), props, end: &shown_end, header: Vec2::ZERO }.id_salt("ended").show(ui, |ui, _| {
            Probe::new(&shown_member).id_salt("member").show(ui);
            // A member of two lines: the row's line is its first line, above the middle of the row.
            Panel::new().id_salt("lines").show(ui, |ui, _| {
                Probe::new(&first).id_salt("first").show(ui);
                Probe::new(&second).id_salt("second").show(ui);
            });
        });
    });
    fixture.room(Vec2::splat(400.0)).settle();
    let (member, end) = (member.borrow().rect, end.borrow().rect);
    assert!((end.center().y - member.center().y).abs() < SLACK, "the end region's probe {end:?} is off the members' line {member:?}");
}

/// A memoized view of one short block.
#[derive(MemoProps)]
struct Short {}

fn short(_: &mut Short, ui: &mut Ui) -> Rect {
    Block::new(Vec2::new(40.0, 10.0)).show(ui).rect
}

/// A row of a tall block and the memoized short view beside it: the block's rect and the view's.
fn row_of_short(ui: &mut Ui) -> (Rect, Rect) {
    let rects = Cell::new((Rect::NOTHING, Rect::NOTHING));
    Panel::new().layout(BodyLayout::row()).id_salt("row").show(ui, |ui, _| {
        let tall = Block::new(Vec2::new(20.0, 30.0)).show(ui).rect;
        let view = MemoView::new("short", Short {}, short).show(ui);
        rects.set((tall, view.unwrap_or(Rect::NOTHING)));
    });
    rects.get()
}

/// A memoized view that holds the row.
#[derive(MemoProps)]
struct HeldRow {}

fn held_row(_: &mut HeldRow, ui: &mut Ui) {
    row_of_short(ui);
}

/// A memoized view in a row sits on the row's line, as the one-line child beside it does, from the first pass that
/// shows it and while it replays. Its content starts a layout room of its own, which left it at the row's top (a menu
/// bar beside an app icon, storytold/photocraft#16113); in its first pass it has no real run yet, so it sits by the
/// extent the row's measuring run found in that pass. A view around the row keeps that first run, and replays it.
#[trial]
fn a_memoized_view_sits_on_the_rows_line() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let rects = row_of_short(ui);
        if !is_measuring(ui.ctx()) && !ui.is_sizing_pass() {
            shown.borrow_mut().push(rects);
        }
    });
    fixture.room(Vec2::splat(400.0)).settle();
    for _ in 0..3 {
        fixture.settle();
    }
    let seen = seen.borrow();
    assert!(seen.len() > 1, "the row showed in several passes: {seen:?}");
    for (pass, (tall, view)) in seen.iter().enumerate() {
        assert!(view.height() > 0.0, "pass {pass}: the view showed: {view:?}");
        assert!((view.center().y - tall.center().y).abs() < SLACK, "pass {pass}: the view {view:?} is off the line of {tall:?}");
    }
    // Held in a view of its own, the row's first run is what that view replays: the replay audit finds it the same as a
    // run.
    let mut fixture = Fixture::new(|ui| {
        MemoView::new("held row", HeldRow {}, held_row).show(ui);
    });
    audit_replays(fixture.ctx(), true);
    fixture.room(Vec2::splat(400.0)).settle();
    for _ in 0..3 {
        fixture.settle();
    }
}

/// A memoized view that holds the memoized short view.
#[derive(MemoProps)]
struct OuterShort {}

fn outer_short(_: &mut OuterShort, ui: &mut Ui) -> Rect {
    MemoView::new("inner short", Short {}, short).show(ui).unwrap_or(Rect::NOTHING)
}

/// A memoized view nested in another sits on the row's line once, as the same view shown alone does: only the outer
/// view is the row's child, so only its room moves down to the line, and the inner view stays at the top of its
/// content.
#[trial]
fn a_memoized_view_nested_in_another_sits_on_the_rows_line_once() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let rects = Cell::new((Rect::NOTHING, Rect::NOTHING));
        Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("row").show(ui, |ui, _| {
            let tall = Block::new(Vec2::new(40.0, 60.0)).show(ui).rect;
            let inner = MemoView::new("outer short", OuterShort {}, outer_short).show(ui);
            rects.set((tall, inner.unwrap_or(Rect::NOTHING)));
        });
        if !is_measuring(ui.ctx()) && !ui.is_sizing_pass() {
            shown.borrow_mut().push(rects.get());
        }
    });
    fixture.room(Vec2::new(400.0, 80.0)).settle();
    for _ in 0..3 {
        fixture.settle();
    }
    let seen = seen.borrow();
    assert!(seen.len() > 1, "the row showed in several passes: {seen:?}");
    for (pass, (tall, inner)) in seen.iter().enumerate() {
        assert!(inner.height() > 0.0, "pass {pass}: the inner view showed: {inner:?}");
        assert!((inner.center().y - tall.center().y).abs() < SLACK, "pass {pass}: the inner view {inner:?} is off the line of {tall:?}");
    }
}

/// A wrapping `SpaceBetween` row whose children fit on one line spreads them over its room: the first starts at the
/// row's start, the last ends at its end, and the short child sits at the middle of the tall one's line. Too narrow
/// for one line, it wraps the last child onto a second line from the row's start. The children keep their ids when
/// the row starts wrapping.
#[trial]
fn a_wrapping_space_between_row_spreads_children_that_fit_one_line() {
    let seen: Rc<[RefCell<Seen>; 2]> = Rc::new(Default::default());
    let row = Rc::new(Cell::new(Rect::NOTHING));
    let (shown, shown_row) = (Rc::clone(&seen), Rc::clone(&row));
    let mut fixture = Fixture::new(move |ui| {
        let layout = BodyLayout::row().wrap(true).align(RowAlign::SpaceBetween);
        let panel = Panel::new().layout(layout).sizing(Sizing::FillWidth).id_salt("spread").show(ui, |ui, _| {
            for (i, (seen, size)) in shown.iter().zip([ITEM, Vec2::new(40.0, 30.0)]).enumerate() {
                Probe::new(seen).size(size).id_salt(i).show(ui);
            }
        });
        shown_row.set(panel.output.rect);
    });
    let mut ids = Vec::new();
    for (width, fits) in [(300.0, true), (70.0, false)] {
        fixture.room(Vec2::new(width, 400.0)).settle();
        ids.push(seen.each_ref().map(|seen| seen.borrow().id));
        let rects = || seen.each_ref().map(|seen| seen.borrow().rect);
        let ([first, last], row) = (rects(), row.get());
        let dump = format!("width {width}: row {row:?}, first {first:?}, last {last:?}");
        assert!((first.min.x - row.min.x).abs() < SLACK, "the first child starts at the row's start: {dump}");
        if fits {
            assert!((last.max.x - row.max.x).abs() < SLACK, "the last child ends at the row's end: {dump}");
            assert!((first.center().y - last.center().y).abs() < SLACK, "the children share one line: {dump}");
        } else {
            assert!(last.top() >= first.bottom() - SLACK, "the last child wraps onto a second line: {dump}");
            assert!((last.min.x - row.min.x).abs() < SLACK, "the second line starts at the row's start: {dump}");
        }
        let settled = rects();
        fixture.idle(3);
        assert_eq!(rects(), settled, "width {width}: the frames that reuse the measurement place the children alike");
    }
    assert_eq!(ids[0], ids[1], "the children keep their ids when the row starts wrapping");
}

/// A wrapping `SpaceBetween` row whose children fit one line but whose direct egui allocation after them wraps onto a
/// second line wraps: the allocation stays inside the row instead of running past its end.
#[trial]
fn a_spread_wrapping_row_wraps_a_direct_allocation_that_takes_a_second_line() {
    let seen: Rc<[RefCell<Seen>; 2]> = Rc::new(Default::default());
    let rects = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let (shown, shown_rects) = (Rc::clone(&seen), Rc::clone(&rects));
    let mut fixture = Fixture::new(move |ui| {
        let layout = BodyLayout::row().wrap(true).align(RowAlign::SpaceBetween);
        let direct = Cell::new(Rect::NOTHING);
        let panel = Panel::new().layout(layout).sizing(Sizing::FillWidth).id_salt("spread").show(ui, |ui, _| {
            for (i, seen) in shown.iter().enumerate() {
                Probe::new(seen).size(Vec2::new(20.0, 10.0)).id_salt(i).show(ui);
            }
            direct.set(ui.allocate_exact_size(Vec2::new(60.0, 10.0), egui::Sense::hover()).0);
        });
        shown_rects.set((panel.output.rect, direct.get()));
    });
    fixture.room(Vec2::new(100.0, 400.0)).settle();
    let (row, direct) = rects.get();
    let first = seen[0].borrow().rect;
    let dump = format!("row {row:?}, first {first:?}, direct {direct:?}");
    assert!(direct.max.x <= row.max.x + SLACK, "the direct allocation ends inside the row: {dump}");
    assert!(direct.top() >= first.bottom() - SLACK, "the direct allocation wraps onto a second line: {dump}");
}

/// A wrapping `SpaceBetween` row whose one line holds a direct egui allocation before its children places them in
/// sequence: no child covers the allocation.
#[trial]
fn a_wrapping_space_between_row_keeps_its_children_clear_of_a_direct_allocation() {
    let seen: Rc<[RefCell<Seen>; 2]> = Rc::new(Default::default());
    let direct = Rc::new(Cell::new(Rect::NOTHING));
    let (shown, shown_direct) = (Rc::clone(&seen), Rc::clone(&direct));
    let mut fixture = Fixture::new(move |ui| {
        let layout = BodyLayout::row().wrap(true).align(RowAlign::SpaceBetween);
        Panel::new().layout(layout).sizing(Sizing::FillWidth).id_salt("spread").show(ui, |ui, _| {
            shown_direct.set(ui.allocate_exact_size(Vec2::new(20.0, 10.0), egui::Sense::hover()).0);
            for (i, seen) in shown.iter().enumerate() {
                Probe::new(seen).size(Vec2::new(20.0, 10.0)).id_salt(i).show(ui);
            }
        });
    });
    fixture.room(Vec2::new(100.0, 400.0)).settle();
    let direct = direct.get();
    for (i, seen) in seen.iter().enumerate() {
        let child = seen.borrow().rect;
        let dump = format!("direct {direct:?}, child {i} {child:?}");
        assert!(!child.shrink(SLACK).intersects(direct), "the child is clear of the direct allocation: {dump}");
    }
}

/// A wrapping `SpaceBetween` row that spreads children of different heights on one line, in an unwrapped row beside a
/// taller block, reports the line its children sit on as its first line: its children sit on the outer row's line.
#[trial]
fn a_spread_wrapping_row_reports_its_spread_line_as_its_first_line() {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING, Rect::NOTHING)));
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        Panel::new().layout(BodyLayout::row()).id_salt("outer").show(ui, |ui, _| {
            let tall = Block::new(Vec2::new(20.0, 50.0)).show(ui).rect;
            let layout = BodyLayout::row().wrap(true).align(RowAlign::SpaceBetween);
            let inner = Panel::new().layout(layout).id_salt("inner").show(ui, |ui, _| {
                let short = Block::new(ITEM).show(ui).rect;
                let big = Block::new(Vec2::new(40.0, 30.0)).show(ui).rect;
                (short, big)
            });
            if !is_measuring(ui.ctx()) {
                let (short, big) = inner.inner.unwrap_or((Rect::NOTHING, Rect::NOTHING));
                shown.set((tall, short, big));
            }
        });
    });
    fixture.room(Vec2::splat(400.0)).settle();
    let (tall, short, big) = seen.get();
    let dump = format!("tall {tall:?}, short {short:?}, big {big:?}");
    assert!(short.height() > 0.0 && big.height() > 0.0, "the inner row showed its blocks: {dump}");
    assert!((short.center().y - big.center().y).abs() < SLACK, "the inner row's blocks share one line: {dump}");
    assert!((short.center().y - tall.center().y).abs() < SLACK, "the inner row's line is the outer row's line: {dump}");
}

/// A wrapping row placed at its end keeps on one line the children that fit it, whatever fractions their widths and
/// the band have: the block it places them in is as wide as they measured, and rounding that width back out of the
/// band does not leave the last child a hair short of room (photocraft#23800: a dialog footer's Export button went to a
/// second line the footer does not show). Its end is the left edge from right to left.
#[trial]
fn an_end_placed_wrapping_row_keeps_children_that_fit_on_one_line() {
    let mut wrapped = Vec::new();
    for direction in [Direction::Ltr, Direction::Rtl] {
        let widths = Rc::new(Cell::new((87.8_f32, 98.4_f32)));
        let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
        let (asked, shown) = (Rc::clone(&widths), Rc::clone(&seen));
        let mut fixture = Fixture::new(move |ui| {
            with_env(
                ui,
                |o| o.direction = Some(direction),
                |ui| {
                    let (first, second) = asked.get();
                    let layout = BodyLayout::row().wrap(true).align(RowAlign::End);
                    let inner = Panel::new()
                        .layout(layout)
                        .sizing(Sizing::FillWidth)
                        .id_salt("end row")
                        .show(ui, |ui, _| (Block::new(Vec2::new(first, 27.3)).show(ui).rect, Block::new(Vec2::new(second, 27.3)).show(ui).rect));
                    if !is_measuring(ui.ctx()) {
                        shown.set(inner.inner.unwrap_or((Rect::NOTHING, Rect::NOTHING)));
                    }
                },
            )
        });
        for (first, second) in [(87.8, 98.4), (84.3, 93.1), (91.7, 102.9), (66.6, 133.3)] {
            widths.set((first, second));
            for step in 0..40 {
                let band = 300.0 + step as f32 * 7.3;
                fixture.room(Vec2::new(band, 200.0)).settle();
                let (a, b) = seen.get();
                assert!(a.width() > 0.0 && b.width() > 0.0, "the row showed its blocks in a band {band} wide: {a:?}, {b:?}");
                if (a.center().y - b.center().y).abs() >= SLACK {
                    wrapped.push(format!("{direction:?} {first} + {second} in {band}: {a:?}, {b:?}"));
                }
            }
        }
    }
    assert!(wrapped.is_empty(), "blocks that fit one line went on two: {wrapped:#?}");
}

/// An unwrapped row in a row sits on the outer row's line by its own line, whatever its alignment: a row that places
/// its block from its start, at its end, centred or spread reports its line as its first line alike.
#[trial]
fn an_unwrapped_row_sits_on_the_outer_line_by_its_line_in_every_alignment() {
    for align in [RowAlign::Start, RowAlign::SpaceBetween, RowAlign::Center, RowAlign::End] {
        let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
        let shown = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            Panel::new().layout(BodyLayout::row()).id_salt("outer").show(ui, |ui, _| {
                let tall = Block::new(Vec2::new(20.0, 30.0)).show(ui).rect;
                let short = Panel::new().layout(BodyLayout::row().align(align)).id_salt("inner").show(ui, |ui, _| Block::new(ITEM).show(ui).rect);
                if !is_measuring(ui.ctx()) {
                    shown.set((tall, short.inner.unwrap_or(Rect::NOTHING)));
                }
            });
        });
        fixture.room(Vec2::splat(400.0)).settle();
        let (tall, short) = seen.get();
        assert!(short.height() > 0.0, "{align:?}: the inner row showed its block: {short:?}");
        assert!((short.center().y - tall.center().y).abs() < SLACK, "{align:?}: the inner row's block {short:?} is off the line of {tall:?}");
    }
}

/// A Row in right-to-left holding a vertically scrolling container (content-sized, then filling its height) beside a
/// probe: the container, the probe inside it and the probe beside it are finite, and the container lies in the row.
#[trial]
fn a_scrolling_container_in_a_right_to_left_row_measures_and_shows_finite() {
    use craft_ui::contract::Scroll;
    use craft_ui_test_kit::body::Slab;
    for (sizing, wide) in [(Sizing::Content, 40.0), (Sizing::FillHeight, 40.0), (Sizing::Content, 2000.0), (Sizing::FillHeight, 2000.0)] {
        let (inside, beside) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
        let (region, rects) = lay_out(Some(Direction::Rtl), |ui| {
            let row = Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("row").show(ui, |ui, _| {
                let props = ContainerProps::new().scroll(Scroll::vertical()).sizing(sizing);
                let panel = Slab::new(props).id_salt("settings").show(ui, |ui, _| {
                    Probe::new(&inside).size(Vec2::new(120.0, 400.0)).id_salt("inside").show(ui);
                });
                Probe::new(&beside).size(Vec2::new(wide, 10.0)).sizing(Sizing::FillWidth).id_salt("beside").show(ui);
                panel.output.rect
            });
            vec![row.output.rect, row.inner.unwrap_or(Rect::NOTHING)]
        });
        let (inside, beside) = (inside.into_inner().rect, beside.into_inner().rect);
        let finite = |rect: Rect| rect.min.is_finite() && rect.max.is_finite();
        let (row, panel) = (rects[0], rects[1]);
        let dump = format!("{sizing:?}: region {region:?}, row {row:?}, panel {panel:?}, inside {inside:?}, beside {beside:?}");
        assert!(finite(row) && finite(panel) && finite(inside) && finite(beside), "every rect is finite: {dump}");
        assert!(panel.width() > 100.0 && panel.max.x <= region.max.x + SLACK, "the container shows in the row: {dump}");
        assert!(panel.min.x > beside.max.x - SLACK, "under RTL the container is right of the probe after it: {dump}");
    }
}

/// A labelled container with a footer, shown in a rect narrower than its padding, in either direction: its measuring
/// run places the footer under the control column of a line with no room, and the container shows.
#[trial]
fn a_labelled_container_narrower_than_its_padding_places_its_footer() {
    use craft_ui::contract::{FooterRegion, Pad, SideLabel};
    use craft_ui_test_kit::body::Slab;
    for direction in [Direction::Ltr, Direction::Rtl] {
        let (_, rects) = lay_out(Some(direction), |ui| {
            let at = Rect::from_min_size(ui.available_rect_before_wrap().min, Vec2::new(4.0, 60.0));
            let props = ContainerProps::new().label(SideLabel::new()).footer(FooterRegion::new()).pad(Pad::Regular).sizing(Sizing::FillWidth);
            let narrow = ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
                Slab::new(props).label("Balance").id_salt("field").show(ui, |ui, _| {
                    Block::new(ITEM).show(ui);
                })
            });
            vec![narrow.inner.output.rect]
        });
        assert!(rects[0].min.is_finite() && rects[0].max.is_finite(), "{direction:?}: the container shows at {:?}", rects[0]);
    }
}

/// Measured in a width without a bound, a Row in a Row is offered a width without a bound as well, in either
/// direction, so the two together measure as the inner one's block does alone in a Row.
#[trial]
fn a_row_in_a_row_measures_in_an_unbounded_width() {
    let row = || Panel::new().layout(BodyLayout::row()).sizing(Sizing::Content);
    for direction in [Direction::Ltr, Direction::Rtl] {
        let sizes = Cell::new((Vec2::ZERO, Vec2::ZERO));
        lay_out(Some(direction), |ui| {
            let unbounded = Proposal::Width(f32::INFINITY);
            let alone = row().id_salt("alone").measure_in(ui, unbounded, |ui, _| {
                Block::new(ITEM).show(ui);
            });
            let nested = row().id_salt("outer").measure_in(ui, unbounded, |ui, _| {
                row().id_salt("inner").show(ui, |ui, _| {
                    Block::new(ITEM).show(ui);
                });
            });
            sizes.set((alone, nested));
            Vec::new()
        });
        let (alone, nested) = sizes.get();
        assert!((alone - ITEM).abs().max_elem() < SLACK, "{direction:?}: the row is as large as its block: {alone:?}");
        assert!((nested - alone).abs().max_elem() < SLACK, "{direction:?}: the row around it adds nothing: {nested:?} against {alone:?}");
    }
}

/// A content-sized Row holding a leaf 8 wide and 0 tall after a 40-wide one is as wide as the same Row with that leaf
/// 1 tall, and a content-sized Stack holding a leaf 0 wide and 8 tall below a 10-tall one is as tall as the same Stack
/// with that leaf 1 wide: the leaf's other side and the gap before it both count.
#[trial]
fn a_leaf_that_measures_zero_on_one_side_keeps_its_other_side_in_the_body() {
    let measured = |layout: &BodyLayout, edge: Vec2| {
        lay_out(None, |ui| {
            let (first, last) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
            let panel = Panel::new().layout(layout.clone()).sizing(Sizing::Content).id_salt("body").show(ui, |ui, _| {
                Probe::new(&first).size(ITEM).id_salt("first").show(ui);
                Probe::new(&last).size(edge).id_salt("edge").show(ui);
            });
            vec![panel.output.rect]
        })
        .1[0]
    };
    for (layout, edge, along) in [(BodyLayout::row(), Vec2::new(8.0, 0.0), 0), (BodyLayout::stack(), Vec2::new(0.0, 8.0), 1)] {
        let (zero, shown) = (measured(&layout, edge), measured(&layout, edge.max(Vec2::splat(1.0))));
        assert!(shown.size()[along] > ITEM[along] + edge[along], "{layout:?}: the body with a shown leaf counts a gap: {shown:?}");
        assert!(
            (zero.size()[along] - shown.size()[along]).abs() < SLACK,
            "{layout:?}: the body takes the {edge:?} leaf's extent and the gap before it, as for a shown leaf {shown:?}: {zero:?}"
        );
    }
}

/// An inline fill container marked `fixed_extent` still participates in parent `fill_share` allocation, keeps
/// footer measurements, excludes frame padding from `measured_body`, and measures scrolling and non-given containers.
#[trial]
fn fixed_extent_inline_fill_shares_room_and_measures_footer() {
    use craft_ui::contract::{FooterRegion, Mount, Overlay, Pad, Scroll};
    use craft_ui_test_kit::body::Slab;
    let (top_seen, shared_seen, footed_body, footed_panel, padded_panel, scroll_inner, layer_seen, layer_panel) = (
        RefCell::new(Seen::default()),
        RefCell::new(Seen::default()),
        RefCell::new(Seen::default()),
        RefCell::new(Rect::NOTHING),
        RefCell::new(Rect::NOTHING),
        RefCell::new(Seen::default()),
        RefCell::new(Seen::default()),
        RefCell::new(Rect::NOTHING),
    );
    let scroll_h = std::cell::Cell::new(50.0_f32);
    let mut frames = Frames::new();
    let run = |ui: &mut egui::Ui| {
        ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(300.0, 200.0))), |ui| {
            Slab::new(ContainerProps::new().layout(BodyLayout::stack()).sizing(Sizing::Fill)).id_salt("outer").show(ui, |ui, _| {
                Probe::new(&top_seen).size(Vec2::new(100.0, 50.0)).id_salt("top").show(ui);
                Slab::new(ContainerProps::new().sizing(Sizing::Fill).fixed_extent()).id_salt("fixed_inline").show(ui, |ui, _| {
                    Probe::new(&shared_seen).sizing(Sizing::Fill).id_salt("inner").show(ui);
                });
            });
        });
        ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(egui::Pos2::new(0.0, 220.0), Vec2::new(300.0, 200.0))), |ui| {
            let footed = ContainerProps::new().sizing(Sizing::Fill).footer(FooterRegion::new()).fixed_extent();
            let resp = Slab::new(footed).id_salt("footed").show(ui, |ui, _| {
                Probe::new(&footed_body).sizing(Sizing::Fill).id_salt("footed_inner").show(ui);
            });
            *footed_panel.borrow_mut() = resp.output.rect;
        });
        ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(egui::Pos2::new(0.0, 440.0), Vec2::new(200.0, 80.0))), |ui| {
            let padded = ContainerProps::new().sizing(Sizing::Fill).pad(Pad::Regular).fixed_extent();
            let resp = Slab::new(padded).id_salt("padded_fixed").show(ui, |_, _| {});
            *padded_panel.borrow_mut() = resp.output.rect;
        });
        ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(egui::Pos2::new(0.0, 540.0), Vec2::new(200.0, 100.0))), |ui| {
            let scrolled = ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical()).fixed_extent();
            Slab::new(scrolled).id_salt("scrolled_fixed").show(ui, |ui, _| {
                Probe::new(&scroll_inner).size(Vec2::new(100.0, scroll_h.get())).sizing(Sizing::FillWidth).id_salt("scroll_child").show(ui);
            });
        });
        let layered = ContainerProps::new().mount(Mount::Layer(Overlay::floating())).fixed_extent();
        let resp = Slab::new(layered).id_salt("layered_fixed").show(ui, |ui, _| {
            Probe::new(&layer_seen).size(Vec2::new(60.0, 24.0)).id_salt("layer_child").show(ui);
        });
        *layer_panel.borrow_mut() = resp.output.rect;
    };
    frames.idle(3, &run);
    let width_without_bar = scroll_inner.borrow().rect.width();
    scroll_h.set(300.0);
    frames.idle(1, &run);
    let width_with_bar = scroll_inner.borrow().rect.width();
    assert!(
        width_with_bar < width_without_bar - 1.0,
        "scrolling fixed_extent container must update scroll extent in the same frame ({width_without_bar} -> {width_with_bar})"
    );
    let shared_rect = shared_seen.borrow().rect;
    assert!(
        shared_rect.height() <= 155.0 && shared_rect.height() >= 100.0,
        "inline fixed_extent container must take shared remaining height (~150), got {shared_rect:?}"
    );
    let body_rect = footed_body.borrow().rect;
    let panel_rect = *footed_panel.borrow();
    assert!(
        body_rect.bottom() <= panel_rect.bottom() - 10.0,
        "fixed_extent container with footer must reserve footer height below body ({body_rect:?} inside {panel_rect:?})"
    );
    let padded_rect = *padded_panel.borrow();
    assert!(
        (padded_rect.height() - 80.0).abs() <= 0.5 && (padded_rect.width() - 200.0).abs() <= 0.5,
        "padded fixed_extent container must equal its room (200x80) without double-counting padding: {padded_rect:?}"
    );
    let layer_rect = *layer_panel.borrow();
    assert!(
        layer_rect.width() < 120.0 && layer_rect.height() < 80.0,
        "non-inline fixed_extent container without given axes must measure its content (~60x24), got {layer_rect:?}"
    );
}

/// A `fixed_extent` container preserves measuring runs when its body layout depends on them: two `Sizing::Fill`
/// children share room equally from the first frame (and when added dynamically after the shortcut was active), and a
/// centered row stays centered rather than falling back to start alignment.
#[trial]
fn fixed_extent_preserves_fill_sharing_and_centered_row_measurements() {
    use craft_ui::contract::{Mount, ShellPane};
    use craft_ui_test_kit::body::Slab;

    let first = RefCell::new(Seen::default());
    let second = RefCell::new(Seen::default());
    let centered = RefCell::new(Seen::default());
    let room_w = std::cell::Cell::new(300.0_f32);
    let mut frames = Frames::new();
    let run = |ui: &mut egui::Ui| {
        let w = room_w.get();
        let pane_rect = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(w, 200.0));
        let pane_props = ContainerProps::new().mount(Mount::Pane(ShellPane::new("fill_pane").at(pane_rect))).fixed_extent();
        Slab::new(pane_props).id_salt("fill_pane").show(ui, |ui, _| {
            Probe::new(&first).sizing(Sizing::Fill).id_salt("fill_a").show(ui);
            Probe::new(&second).sizing(Sizing::Fill).id_salt("fill_b").show(ui);
        });

        let center_rect = Rect::from_min_size(egui::Pos2::new(0.0, 220.0), Vec2::new(w, 60.0));
        let center_props = ContainerProps::new()
            .mount(Mount::Pane(ShellPane::new("center_pane").at(center_rect)))
            .layout(BodyLayout::row().align(RowAlign::Center))
            .fixed_extent();
        Slab::new(center_props).id_salt("center_pane").show(ui, |ui, _| {
            Probe::new(&centered).size(Vec2::new(60.0, 20.0)).id_salt("center_child").show(ui);
        });
    };

    // Frame 1 (fresh pane): two Sizing::Fill children share height equally (~100 each) and centered row centers x.
    frames.idle(1, &run);
    assert!(
        (first.borrow().rect.height() - 100.0).abs() <= 2.0 && (second.borrow().rect.height() - 100.0).abs() <= 2.0,
        "fresh fixed_extent pane with two Fill children must share equally: {:?} vs {:?}",
        first.borrow().rect,
        second.borrow().rect
    );
    let center_x = centered.borrow().rect.center().x;
    assert!((center_x - 150.0).abs() <= 1.0, "fresh fixed_extent centered row must center at x=150, got {center_x}");

    // Resizing keeps centered alignment.
    room_w.set(240.0);
    frames.idle(1, &run);
    let center_x = centered.borrow().rect.center().x;
    assert!((center_x - 120.0).abs() <= 1.0, "resized fixed_extent centered row must center at x=120, got {center_x}");

    // Transition from 1 Fill child (eligible for shortcut) -> 2 Sizing::Fill children still shares equally,
    // and 1 Fill child -> 1 Fill child + fixed sibling after it keeps the fixed sibling inside the pane.
    let dyn_a = RefCell::new(Seen::default());
    let dyn_b = RefCell::new(Seen::default());
    let show_b = std::cell::Cell::new(false);
    let mut dyn_frames = Frames::new();
    let dyn_run = |ui: &mut egui::Ui| {
        let rect = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(200.0, 200.0));
        let props = ContainerProps::new().mount(Mount::Pane(ShellPane::new("dyn_pane").at(rect))).fixed_extent();
        Slab::new(props).id_salt("dyn_pane").show(ui, |ui, _| {
            Probe::new(&dyn_a).sizing(Sizing::Fill).id_salt("dyn_a").show(ui);
            if show_b.get() {
                Probe::new(&dyn_b).sizing(Sizing::Fill).id_salt("dyn_b").show(ui);
            }
        });
    };
    dyn_frames.idle(2, &dyn_run);
    show_b.set(true);
    dyn_frames.idle(1, &dyn_run);
    assert!(
        (dyn_a.borrow().rect.height() - 100.0).abs() <= 2.0 && (dyn_b.borrow().rect.height() - 100.0).abs() <= 2.0,
        "adding a second Fill child after shortcut must still share equally: {:?} vs {:?}",
        dyn_a.borrow().rect,
        dyn_b.borrow().rect
    );

    let fa_fill = RefCell::new(Seen::default());
    let dyn_fixed = RefCell::new(Seen::default());
    let mut fixed_after_frames = Frames::new();
    let fixed_mode = std::cell::Cell::new(false);
    let fixed_after_run = |ui: &mut egui::Ui| {
        let rect = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(200.0, 200.0));
        let props = ContainerProps::new().mount(Mount::Pane(ShellPane::new("fixed_after_pane").at(rect))).fixed_extent();
        Slab::new(props).id_salt("fixed_after_pane").show(ui, |ui, _| {
            Probe::new(&fa_fill).sizing(Sizing::Fill).id_salt("fa_fill").show(ui);
            if fixed_mode.get() {
                Probe::new(&dyn_fixed).size(Vec2::new(60.0, 40.0)).id_salt("fa_fixed").show(ui);
            }
        });
    };
    fixed_after_frames.idle(2, &fixed_after_run);
    fixed_mode.set(true);
    fixed_after_frames.idle(1, &fixed_after_run);
    assert!(
        fa_fill.borrow().rect.height() < 165.0
            && fa_fill.borrow().rect.bottom() <= dyn_fixed.borrow().rect.top()
            && dyn_fixed.borrow().rect.bottom() <= 200.5,
        "adding a fixed child after a Fill child must reserve space rather than overflowing: fill={:?}, fixed={:?}",
        fa_fill.borrow().rect,
        dyn_fixed.borrow().rect
    );

    // Weighted Fill children (< 1.0 weight each) still share equally on the first frame.
    let w_a = RefCell::new(Seen::default());
    let w_b = RefCell::new(Seen::default());
    let mut w_frames = Frames::new();
    let w_run = |ui: &mut egui::Ui| {
        let rect = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(200.0, 200.0));
        let props = ContainerProps::new().mount(Mount::Pane(ShellPane::new("weighted_pane").at(rect))).fixed_extent();
        Slab::new(props).id_salt("weighted_pane").show(ui, |ui, _| {
            Probe::new(&w_a).sizing(Sizing::Fill).fill_weight(0.25).id_salt("w_a").show(ui);
            Probe::new(&w_b).sizing(Sizing::Fill).fill_weight(0.25).id_salt("w_b").show(ui);
        });
    };
    w_frames.idle(1, &w_run);
    assert!(
        (w_a.borrow().rect.height() - 100.0).abs() <= 2.0 && (w_b.borrow().rect.height() - 100.0).abs() <= 2.0,
        "weighted Fill children in fixed_extent pane must share equally: {:?} vs {:?}",
        w_a.borrow().rect,
        w_b.borrow().rect
    );

    // A start-aligned Row transitioning from 1 fill child -> 2 children recovers row line alignment.
    let row_fill = RefCell::new(Seen::default());
    let row_tall = RefCell::new(Seen::default());
    let show_tall = std::cell::Cell::new(false);
    let mut row_frames = Frames::new();
    let row_run = |ui: &mut egui::Ui| {
        let rect = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(240.0, 80.0));
        let props = ContainerProps::new().mount(Mount::Pane(ShellPane::new("row_dyn_pane").at(rect))).layout(BodyLayout::row()).fixed_extent();
        Slab::new(props).id_salt("row_dyn_pane").show(ui, |ui, _| {
            Probe::new(&row_fill).size(Vec2::new(40.0, 12.0)).id_salt("row_short").show(ui);
            if show_tall.get() {
                Probe::new(&row_tall).size(Vec2::new(40.0, 40.0)).id_salt("row_tall").show(ui);
            }
        });
    };
    row_frames.idle(2, &row_run);
    show_tall.set(true);
    row_frames.idle(1, &row_run);
    assert!(
        (row_fill.borrow().rect.center().y - row_tall.borrow().rect.center().y).abs() <= 1.0
            && row_tall.borrow().rect.left() > row_fill.borrow().rect.right(),
        "adding a second child to a fixed_extent Row must align both on the row line: short={:?}, tall={:?}",
        row_fill.borrow().rect,
        row_tall.borrow().rect
    );

    // A lone filling MemoView inside a fixed_extent pane runs in one pass without triggering discard oscillations,
    // and still splits room equally if a second filling child appears later.
    thread_local! {
        static MEMO_FILL_SEEN: RefCell<Seen> = RefCell::new(Seen::default());
    }
    #[derive(MemoProps)]
    struct FillMemo {
        tick: u32,
    }
    fn fill_memo(_: &mut FillMemo, ui: &mut Ui) {
        MEMO_FILL_SEEN.with(|seen| {
            Probe::new(seen).sizing(Sizing::Fill).id_salt("memo_fill_inner").show(ui);
        });
    }
    let memo_extra = Rc::new(RefCell::new(Seen::default()));
    let memo_tick = Rc::new(Cell::new(0u32));
    let show_extra = Rc::new(Cell::new(false));
    let (memo_extra_ref, memo_tick_ref, show_extra_ref) = (Rc::clone(&memo_extra), Rc::clone(&memo_tick), Rc::clone(&show_extra));
    let mut memo_fixture = Fixture::new(move |ui| {
        let rect = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(200.0, 200.0));
        let props = ContainerProps::new().mount(Mount::Pane(ShellPane::new("memo_pane").at(rect))).fixed_extent();
        Slab::new(props).id_salt("memo_pane").show(ui, |ui, _| {
            MemoView::new("memo_fill", FillMemo { tick: memo_tick_ref.get() }, fill_memo).show(ui);
            if show_extra_ref.get() {
                Probe::new(&memo_extra_ref).sizing(Sizing::Fill).id_salt("memo_extra").show(ui);
            }
        });
    });
    memo_fixture.settle().idle(2);
    memo_tick.set(1);
    memo_fixture.frame(Vec::new());
    assert_eq!(memo_fixture.passes(), 1, "a lone filling MemoView in a fixed_extent pane must run in one pass");
    let memo_rect = MEMO_FILL_SEEN.with(|seen| seen.borrow().rect);
    assert!((memo_rect.height() - 200.0).abs() <= 2.0, "lone filling MemoView fills pane height: {memo_rect:?}");
    show_extra.set(true);
    memo_tick.set(2);
    memo_fixture.idle(1);
    let memo_rect = MEMO_FILL_SEEN.with(|seen| seen.borrow().rect);
    assert!(
        (memo_rect.height() - 100.0).abs() <= 2.0 && (memo_extra.borrow().rect.height() - 100.0).abs() <= 2.0,
        "adding a second Fill child beside a filling MemoView in fixed_extent must share equally: {:?} vs {:?}",
        memo_rect,
        memo_extra.borrow().rect
    );
}

#[trial]
fn fixed_extent_single_fill_preserves_minimum_when_shrunk() {
    use craft_ui::contract::{Mount, ShellPane};
    use craft_ui_test_kit::body::Slab;

    let seen = Rc::new(RefCell::new(Seen::default()));
    let pane_h = Rc::new(Cell::new(80.0_f32));
    let (seen_ref, h_ref) = (Rc::clone(&seen), Rc::clone(&pane_h));
    let mut fixture = Fixture::new(move |ui| {
        let rect = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(200.0, h_ref.get()));
        let props = ContainerProps::new().mount(Mount::Pane(ShellPane::new("min_fill_pane").at(rect))).fixed_extent();
        Slab::new(props).id_salt("min_fill_pane").show(ui, |ui, _| {
            Probe::new(&seen_ref).size(Vec2::new(40.0, 40.0)).sizing(Sizing::Fill).id_salt("min_fill_leaf").show(ui);
        });
    });

    fixture.settle().idle(2);
    assert!((seen.borrow().rect.height() - 80.0).abs() <= SLACK, "fills pane when room exceeds minimum: {:?}", seen.borrow().rect);
    pane_h.set(100.0);
    fixture.frame(Vec::new());
    assert_eq!(fixture.passes(), 1, "shortcut applies when resized room still exceeds minimum");
    assert!((seen.borrow().rect.height() - 100.0).abs() <= SLACK, "fills grown pane: {:?}", seen.borrow().rect);

    pane_h.set(20.0);
    fixture.idle(1);
    assert!(
        seen.borrow().rect.height() >= 40.0 - SLACK,
        "shrinking pane below single filling child minimum must preserve 40.0: {:?}",
        seen.borrow().rect
    );
}

#[trial]
fn fixed_extent_shortcut_preserves_live_min_and_new_filling_views() {
    use craft_ui::contract::{MemoProps, MemoView, Mount, ShellPane};
    use craft_ui_test_kit::body::Slab;

    // Adding a preceding fixed child or growing the leaf's minimum while the shortcut is active must preserve Proposal::Min.
    let seen = Rc::new(RefCell::new(Seen::default()));
    let show_fixed = Rc::new(Cell::new(false));
    let min_h = Rc::new(Cell::new(70.0_f32));
    let (seen_ref, fixed_ref, min_ref) = (Rc::clone(&seen), Rc::clone(&show_fixed), Rc::clone(&min_h));
    let mut min_fixture = Fixture::new(move |ui| {
        let rect = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(200.0, 100.0));
        let props = ContainerProps::new().mount(Mount::Pane(ShellPane::new("live_min_pane").at(rect))).fixed_extent();
        Slab::new(props).id_salt("live_min_pane").show(ui, |ui, _| {
            if fixed_ref.get() {
                Probe::new(&Rc::new(RefCell::new(Seen::default()))).size(Vec2::new(40.0, 50.0)).id_salt("prefix_fixed").show(ui);
            }
            Probe::new(&seen_ref).size(Vec2::new(40.0, min_ref.get())).sizing(Sizing::Fill).id_salt("live_min_leaf").show(ui);
        });
    });
    min_fixture.settle().idle(2);
    show_fixed.set(true);
    min_fixture.idle(1);
    assert!(
        seen.borrow().rect.height() >= 70.0 - SLACK,
        "preceding fixed child must not clamp single Fill child below its minimum 70.0: {:?}",
        seen.borrow().rect
    );

    show_fixed.set(false);
    min_h.set(40.0);
    min_fixture.settle().idle(2);
    min_h.set(120.0);
    min_fixture.idle(1);
    assert!(
        seen.borrow().rect.height() >= 120.0 - SLACK,
        "growing single Fill child minimum above pane room must preserve 120.0: {:?}",
        seen.borrow().rect
    );

    // Two newly shown filling MemoViews in a settled empty fixed_extent pane must share room equally.
    thread_local! {
        static VIEW_A: RefCell<Seen> = RefCell::new(Seen::default());
        static VIEW_B: RefCell<Seen> = RefCell::new(Seen::default());
    }
    #[derive(MemoProps)]
    struct NewFill {
        which: u8,
    }
    fn new_fill(props: &mut NewFill, ui: &mut egui::Ui) {
        if props.which == 0 {
            VIEW_A.with(|s| Probe::new(s).sizing(Sizing::Fill).id_salt("new_fill_a").show(ui));
        } else {
            VIEW_B.with(|s| Probe::new(s).sizing(Sizing::Fill).id_salt("new_fill_b").show(ui));
        }
    }
    let show_views = Rc::new(Cell::new(false));
    let show_ref = Rc::clone(&show_views);
    let mut views_fixture = Fixture::new(move |ui| {
        let rect = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(200.0, 200.0));
        let props = ContainerProps::new().mount(Mount::Pane(ShellPane::new("new_views_pane").at(rect))).fixed_extent();
        Slab::new(props).id_salt("new_views_pane").show(ui, |ui, _| {
            if show_ref.get() {
                MemoView::new("new_a", NewFill { which: 0 }, new_fill).show(ui);
                MemoView::new("new_b", NewFill { which: 1 }, new_fill).show(ui);
            }
        });
    });
    views_fixture.settle().idle(2);
    show_views.set(true);
    views_fixture.idle(1);
    let rect_a = VIEW_A.with(|s| s.borrow().rect);
    let rect_b = VIEW_B.with(|s| s.borrow().rect);
    assert!(
        (rect_a.height() - 100.0).abs() <= 2.0 && (rect_b.height() - 100.0).abs() <= 2.0,
        "two newly-shown filling MemoViews in fixed_extent must split room equally: {rect_a:?} vs {rect_b:?}"
    );
}

/// Runs a `ShellPane` with `layout` at `initial` then resized to `resized`, returning `(container_rect, child_rects)`
/// after settling at `initial` and after resizing to `resized`.
fn run_pane_case(
    label: &'static str,
    layout: BodyLayout,
    (initial, resized): (Vec2, Vec2),
    fixed_extent: bool,
    content_extent: bool,
    with_header_footer: bool,
    children: impl Fn(&mut Ui, &[Rc<RefCell<Seen>>]) + 'static,
) -> ((Rect, Vec<Rect>), (Rect, Vec<Rect>)) {
    use craft_ui::contract::{FooterRegion, Mount, ShellPane};
    use craft_ui_test_kit::body::Slab;

    let size = Rc::new(Cell::new(initial));
    let pane_rect = Rc::new(Cell::new(Rect::NOTHING));
    let seen: Vec<_> = (0..4).map(|_| Rc::new(RefCell::new(Seen::default()))).collect();
    let (size_ref, rect_ref, seen_ref) = (Rc::clone(&size), Rc::clone(&pane_rect), seen.clone());
    let mut fixture = Fixture::new(move |ui| {
        let rect = Rect::from_min_size(egui::Pos2::ZERO, size_ref.get());
        let pane = ShellPane::new(label);
        let pane = if content_extent { pane.at_content_extent(rect) } else { pane.at(rect) };
        let mut props = ContainerProps::new().mount(Mount::Pane(pane)).layout(layout.clone());
        if fixed_extent {
            props = props.fixed_extent();
        }
        if with_header_footer {
            props = props.footer(FooterRegion::new());
        }
        let shown = Slab::new(props).id_salt(label).show(ui, |ui, _| children(ui, &seen_ref));
        rect_ref.set(shown.output.rect);
    });
    fixture.settle().idle(2);
    let first = (pane_rect.get(), seen.iter().map(|s| s.borrow().rect).collect());
    size.set(resized);
    fixture.idle(1);
    let second = (pane_rect.get(), seen.iter().map(|s| s.borrow().rect).collect());
    (first, second)
}

fn assert_rects_match(case: &str, expected: &(Rect, Vec<Rect>), actual: &(Rect, Vec<Rect>)) {
    let diff = |a: Rect, b: Rect| {
        (a.min.x - b.min.x).abs() > SLACK
            || (a.min.y - b.min.y).abs() > SLACK
            || (a.max.x - b.max.x).abs() > SLACK
            || (a.max.y - b.max.y).abs() > SLACK
    };
    assert!(!diff(expected.0, actual.0), "{case}: container rect mismatch: measured {:?} vs fixed {:?}", expected.0, actual.0);
    for (i, (exp, act)) in expected.1.iter().zip(&actual.1).enumerate() {
        assert!(!diff(*exp, *act), "{case}: child {i} rect mismatch: measured {exp:?} vs fixed {act:?}");
    }
}

/// Walks the body layout and layout-memory record configurations (`share`, `share_hits`, `share_least`, `line`,
/// `row_deps`, `row_shrink`, `wraps`, `RowAlign`, `Grid`, `content_extent`, `header`) and verifies that `fixed_extent`
/// matches the always-measured layout both initially and after resize.
#[trial]
fn fixed_extent_shortcut_matches_measured_layout_across_body_configurations() {
    static GRID_COLS: [ColumnWidth; 2] = [ColumnWidth::Fixed(60.0), ColumnWidth::fill(1.0)];
    type CaseFn = Box<dyn Fn(&mut Ui, &[Rc<RefCell<Seen>>])>;
    let cases: Vec<(&'static str, BodyLayout, bool, bool, CaseFn)> = vec![
        (
            "stack_fixed",
            BodyLayout::stack(),
            false,
            false,
            Box::new(|ui, s| {
                Probe::new(&s[0]).size(Vec2::new(60.0, 24.0)).id_salt("a").show(ui);
                Probe::new(&s[1]).size(Vec2::new(80.0, 30.0)).id_salt("b").show(ui);
            }),
        ),
        (
            "stack_single_fill",
            BodyLayout::stack(),
            false,
            false,
            Box::new(|ui, s| {
                Probe::new(&s[0]).size(Vec2::new(40.0, 40.0)).sizing(Sizing::Fill).id_salt("a").show(ui);
            }),
        ),
        (
            "stack_multi_fill",
            BodyLayout::stack(),
            false,
            false,
            Box::new(|ui, s| {
                Probe::new(&s[0]).size(Vec2::new(40.0, 20.0)).sizing(Sizing::Fill).id_salt("a").show(ui);
                Probe::new(&s[1]).size(Vec2::new(40.0, 20.0)).sizing(Sizing::Fill).id_salt("b").show(ui);
            }),
        ),
        (
            "row_start_single",
            BodyLayout::row(),
            false,
            false,
            Box::new(|ui, s| {
                Probe::new(&s[0]).size(Vec2::new(50.0, 24.0)).id_salt("a").show(ui);
            }),
        ),
        (
            "row_start_multi_line",
            BodyLayout::row(),
            false,
            false,
            Box::new(|ui, s| {
                Probe::new(&s[0]).size(Vec2::new(50.0, 18.0)).id_salt("a").show(ui);
                Probe::new(&s[1]).size(Vec2::new(50.0, 36.0)).id_salt("b").show(ui);
            }),
        ),
        (
            "row_start_shrink",
            BodyLayout::row(),
            false,
            false,
            Box::new(|ui, s| {
                let r = ConditionalDemand { common: Common::new() }.id_salt("shrink").show(ui).rect;
                s[0].borrow_mut().rect = r;
                Probe::new(&s[1]).size(Vec2::new(90.0, 20.0)).id_salt("b").show(ui);
            }),
        ),
        (
            "row_start_multi_fill",
            BodyLayout::row(),
            false,
            false,
            Box::new(|ui, s| {
                Probe::new(&s[0]).size(Vec2::new(20.0, 20.0)).sizing(Sizing::Fill).id_salt("a").show(ui);
                Probe::new(&s[1]).size(Vec2::new(20.0, 20.0)).sizing(Sizing::Fill).id_salt("b").show(ui);
            }),
        ),
        (
            "row_wrap",
            BodyLayout::row().wrap(true),
            false,
            false,
            Box::new(|ui, s| {
                Probe::new(&s[0]).size(Vec2::new(110.0, 20.0)).id_salt("a").show(ui);
                Probe::new(&s[1]).size(Vec2::new(110.0, 20.0)).id_salt("b").show(ui);
            }),
        ),
        (
            "row_center",
            BodyLayout::row().align(RowAlign::Center),
            false,
            false,
            Box::new(|ui, s| {
                Probe::new(&s[0]).size(Vec2::new(40.0, 20.0)).id_salt("a").show(ui);
            }),
        ),
        (
            "row_space_between",
            BodyLayout::row().align(RowAlign::SpaceBetween),
            false,
            false,
            Box::new(|ui, s| {
                Probe::new(&s[0]).size(Vec2::new(40.0, 20.0)).id_salt("a").show(ui);
                Probe::new(&s[1]).size(Vec2::new(40.0, 20.0)).id_salt("b").show(ui);
            }),
        ),
        (
            "grid",
            BodyLayout::grid(&GRID_COLS),
            false,
            false,
            Box::new(|ui, s| {
                Probe::new(&s[0]).size(Vec2::new(40.0, 20.0)).id_salt("a").show(ui);
                Probe::new(&s[1]).size(Vec2::new(40.0, 30.0)).id_salt("b").show(ui);
            }),
        ),
        (
            "content_extent",
            BodyLayout::stack(),
            true,
            false,
            Box::new(|ui, s| {
                Probe::new(&s[0]).size(Vec2::new(80.0, 30.0)).id_salt("a").show(ui);
            }),
        ),
        (
            "with_header",
            BodyLayout::stack(),
            false,
            true,
            Box::new(|ui, s| {
                Probe::new(&s[0]).size(Vec2::new(80.0, 30.0)).id_salt("a").show(ui);
            }),
        ),
    ];

    let rooms = (Vec2::new(200.0, 160.0), Vec2::new(140.0, 100.0));
    for (name, layout, content_extent, with_header, build) in cases {
        let build = Rc::new(build);
        let b1 = Rc::clone(&build);
        let b2 = Rc::clone(&build);
        let (m0, m1) = run_pane_case(name, layout.clone(), rooms, false, content_extent, with_header, move |ui, s| b1(ui, s));
        let (f0, f1) = run_pane_case(name, layout, rooms, true, content_extent, with_header, move |ui, s| b2(ui, s));
        assert_rects_match(&format!("{name}@initial"), &m0, &f0);
        assert_rects_match(&format!("{name}@resized"), &m1, &f1);
    }
}

/// The widths a body unit of a filling row, beside a block, sees in the measuring runs of a window wide enough for both,
/// under the app's `RowUnitCount` when `count` names one.
fn unit_rooms(count: Option<craft_ui::layout::RowUnitCount>) -> Vec<f32> {
    let saw = Rc::new(RefCell::new(Vec::new()));
    let found = Rc::clone(&saw);
    let mut fixture = Fixture::new(move |ui| {
        Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("outer").show(ui, |ui, _| {
            Panel::new().layout(BodyLayout::Stack).id_salt("unit").show(ui, |ui, _| {
                if is_measuring(ui.ctx()) {
                    found.borrow_mut().push(ui.available_rect_before_wrap().width());
                }
                Block::new(Vec2::new(120.0, LINE)).show(ui);
            });
            Block::new(Vec2::new(180.0, LINE)).show(ui);
        });
    });
    if let Some(count) = count {
        fixture.root_value(count);
    }
    fixture.room(Vec2::new(800.0, 300.0)).settle();
    saw.take()
}

/// By default a row given its width counts a body unit in the room it has left of its line, so what the unit holds
/// measures as it then runs (a picture at the width it shows, a label beside or above its control as it stands there);
/// under `RowUnitCount::Asked` it counts the unit in a room unbounded along x, at the width the unit asks for.
#[trial]
fn a_row_counts_a_body_unit_in_its_room_unless_the_app_counts_it_at_the_width_it_asks_for() {
    let room = unit_rooms(None);
    assert!(!room.is_empty() && room.iter().all(|width| width.is_finite()), "by default the unit is counted in a room: {room:?}");
    let asked = unit_rooms(Some(craft_ui::layout::RowUnitCount::Asked));
    assert!(asked.iter().any(|width| !width.is_finite()), "under Asked the unit is counted unbounded: {asked:?}");
}
