//! A tile grid, also one in a stack, shows across the column of a `Grid` that takes its width from the grid's cells, so
//! its row is as high as the lines of tiles it shows there.

use craft_behavior::{ColumnWidth, DisplayOrder, ItemSource, Sense, SizeHint, keyed};
use craft_i18n::Direction;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, Common, Component, Container, ContainerProps, Cx, EndRegion, Role};
use craft_ui::contract::{Gap, LeastWidth, MemoView, Pad, Scroll, Sizing};
use craft_ui::contract::{Props as _, Show as _, ShowCollection as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout::GridFit;
use craft_ui::layout_components::{Grid, Stack};
use craft_ui::list::ThumbAspect;
use craft_ui::popover::Popover;
use craft_ui::runtime::env::Env;
use craft_ui::style::{StyleCx, SurfaceKind};
use craft_ui::testing::{Fixture, is_measuring, last_pass_measuring_runs, pointer, trial};
use craft_ui::tile_grid::{Tile, TileGrid};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Rect, Response, Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const SNAP: f32 = 1.0;
const ROOM: f32 = 480.0;
/// More than the gap between two rows or columns.
const MOST_GAP: f32 = 20.0;
/// Wider than two tiles.
const WIDE: &str = "A button with a name that is wider than two of the tiles beside it";

/// The stacks that fill their width around the tiles.
#[derive(Clone, Copy, Debug, PartialEq)]
enum InStack {
    No,
    One,
    Nested,
    /// The stack is in the memoized view with the tiles, when there is one.
    InView,
}

/// How a grid of three rows holds its tiles.
#[derive(Clone, Copy, Debug)]
struct Case {
    columns: &'static [ColumnWidth],
    fit: GridFit,
    /// The tiles are in a memoized view of their own.
    memo: bool,
    stack: InStack,
    /// The wide button comes before the tiles.
    wide_first: bool,
    popover: bool,
}

const PLAIN: Case =
    Case { columns: &[ColumnWidth::Content], fit: GridFit::Stack, memo: false, stack: InStack::No, wide_first: false, popover: false };

fn two_tiles(fill_width: &mut bool, ui: &mut Ui) -> Rect {
    let keys = [0_usize, 1];
    let source = keyed(&keys, |key: &usize| *key);
    let grid = TileGrid::new("Items").surface(SurfaceKind::Sunken).pad(Pad::Control);
    let grid = if *fill_width { grid.sizing(Sizing::FillWidth) } else { grid };
    let shown = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")).thumb(ThumbAspect::SQUARE, |_, _| {}));
    shown.response.response.rect
}

fn tiles(ui: &mut Ui, memo: bool, mut fill_width: bool) -> Rect {
    if !memo {
        return two_tiles(&mut fill_width, ui);
    }
    MemoView::new("tiles", fill_width, two_tiles).show(ui).expect("the tiles are in view")
}

/// The tiles in the stacks and the memoized view that `case` asks for.
fn held_tiles(ui: &mut Ui, case: Case) -> Rect {
    fn in_stack(ui: &mut Ui, salt: &str, show: impl FnMut(&mut Ui) -> Rect) -> Rect {
        let mut show = show;
        Stack::new().id_salt(salt).fill_width().show(ui, |ui, _| show(ui)).inner.expect("the stack shows")
    }
    match case.stack {
        InStack::No => tiles(ui, case.memo, false),
        InStack::One => in_stack(ui, "tiles", |ui| tiles(ui, case.memo, false)),
        InStack::Nested => in_stack(ui, "around", |ui| in_stack(ui, "tiles", |ui| tiles(ui, case.memo, false))),
        InStack::InView => {
            let view = MemoView::new("stack", false, |fill_width: &mut bool, ui: &mut Ui| in_stack(ui, "tiles", |ui| two_tiles(fill_width, ui)));
            view.show(ui).expect("the stack is in view")
        }
    }
}

/// The rects of the three rows from the top: the tiles, the wide button and a button after them, each beside an empty
/// cell for every further column.
fn rows(ui: &mut Ui, case: Case) -> Option<[Rect; 3]> {
    let shown = Grid::new(case.columns).fit(case.fit).gap(Gap::Tight).show(ui, |ui, _| {
        let mut seen = [Rect::NOTHING; 3];
        for (row, rect) in seen.iter_mut().enumerate() {
            *rect = if row == 2 {
                Button::new("After").show(ui).rect
            } else if (row == 0) == case.wide_first {
                Button::new(WIDE).show(ui).rect
            } else {
                held_tiles(ui, case)
            };
            for _ in 1..case.columns.len() {
                craft_ui::layout::empty_cell(ui);
            }
        }
        seen
    });
    shown.inner
}

/// The rects `show` returns once the fixture settled, and the fixture. A settled frame measures nothing.
fn settled<const N: usize, F>(what: &str, width: f32, show: F) -> ([Rect; N], Fixture)
where
    F: Fn(&mut Ui) -> Option<[Rect; N]> + 'static,
{
    let seen = Rc::new(Cell::new(None));
    let held = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui: &mut Ui| held.set(show(ui)));
    fixture.room(Vec2::new(width, 1200.0)).settle();
    let runs = last_pass_measuring_runs(fixture.ctx());
    assert!(runs.is_empty(), "{what}: a settled frame measures nothing: {runs:?}");
    (seen.get().unwrap_or_else(|| panic!("{what}: the grid shows")), fixture)
}

/// The tiles stand side by side, and the rows `show` returns follow each other a gap apart.
fn assert_rows_close<const N: usize>(what: &str, width: f32, show: impl Fn(&mut Ui) -> Option<[Rect; N]> + 'static) {
    let (rows, fixture) = settled(what, width, show);
    let [first, second] = ["Tile 0", "Tile 1"].map(|name| fixture.by_label(name).unwrap_or_else(|| panic!("{what}: {name} shows")).rect);
    assert!((first.top() - second.top()).abs() < 1.0 && first.right() <= second.left(), "{what}: the tiles stand side by side");
    for pair in rows.windows(2) {
        let gap = pair[1].top() - pair[0].bottom();
        assert!((0.0..MOST_GAP).contains(&gap), "{what}: a row follows the one before it a gap apart, not {gap}: {rows:?}");
    }
}

fn assert_case(case: Case) {
    assert_rows_close(&format!("{case:?}"), ROOM, move |ui| {
        if case.popover { Popover::new("Rows", Bind::given(true)).show(ui, |ui, _| rows(ui, case)).inner.flatten() } else { rows(ui, case) }
    });
}

#[trial]
fn tiles_take_the_width_of_the_other_even_column() {
    assert_rows_close("a wide button in the second even column", 1000.0, |ui| {
        Grid::new(&[ColumnWidth::Even, ColumnWidth::Even])
            .gap(Gap::Tight)
            .show(ui, |ui, _| {
                let tiles = two_tiles(&mut false, ui);
                Button::new(WIDE).show(ui);
                let next = Button::new("Next").show(ui).rect;
                craft_ui::layout::empty_cell(ui);
                [tiles, next, Button::new("After").show(ui).rect]
            })
            .inner
    });
}

#[trial]
fn a_stack_of_tiles_fits_the_room_left_in_an_even_column() {
    const WIDTH: f32 = 440.0;
    for fill_width in [false, true] {
        let [direct, stacked] = [false, true].map(|stacked| {
            let ([lead, tiles, next], fixture) = settled("two even columns", WIDTH, move |ui| {
                let grid = Grid::new(&[ColumnWidth::Even; 2]).gap(Gap::Tight);
                let grid = if fill_width { grid.fill_width() } else { grid };
                grid.show(ui, |ui, _| {
                    let lead = Text::new("The first column holds a line of text that wraps to the room it has beside the tiles").show(ui).rect;
                    let stack = if stacked { InStack::One } else { InStack::No };
                    let tiles = held_tiles(ui, Case { stack, ..PLAIN });
                    [lead, tiles, Button::new("Next").show(ui).rect]
                })
                .inner
            });
            let [first, second] = ["Tile 0", "Tile 1"].map(|name| fixture.by_label(name).expect("the tile shows").rect);
            assert!(lead.right() <= tiles.left() && lead.bottom() > tiles.top(), "the columns stand beside each other: {lead:?} {tiles:?}");
            assert!(tiles.left() - lead.left() > WIDTH - tiles.left() + MOST_GAP, "the even column is wider than the room left: {lead:?} {tiles:?}");
            let what = format!("stacked {stacked}, fill_width {fill_width}");
            assert!(first.bottom() <= second.top(), "{what}: the tiles wrap in the room left: {first:?} {second:?}");
            for rect in [first, second, tiles] {
                assert!(rect.right() <= WIDTH + SNAP, "{what}: {rect:?} stays within the grid's room");
            }
            let gap = next.top() - tiles.bottom();
            assert!((0.0..MOST_GAP).contains(&gap), "the next row follows the tiles with a gap of {gap}");
            [first, second, next]
        });
        // In a grid that is given its width, a stack that fills it asks for a wider column than the tiles do.
        for (direct, stacked) in direct.into_iter().zip(stacked).filter(|_| !fill_width) {
            let apart = (direct.min - stacked.min).length().max((direct.max - stacked.max).length());
            assert!(apart <= SNAP, "the tiles show in the same place: {direct:?} {stacked:?}");
        }
    }
}

/// Every child that fills its width in an `Even` column that reaches past the grid's room ends at the room's edge.
#[trial]
fn a_child_that_fills_an_even_column_past_the_room_ends_in_the_room() {
    const WIDTH: f32 = 440.0;
    let ([lead, button, stack, view], _) = settled("two even columns", WIDTH, |ui| {
        Grid::new(&[ColumnWidth::Even; 2])
            .gap(Gap::Tight)
            .show(ui, |ui, _| {
                let text = "The first column holds a line of text that wraps to the room it has beside the tiles";
                let lead = Text::new(text).show(ui).rect;
                let button = Button::new("Fill").sizing(Sizing::FillWidth).show(ui).rect;
                craft_ui::layout::empty_cell(ui);
                let stack = Stack::new().fill_width().show(ui, |ui, _| _ = Button::new("In a stack").show(ui)).output.rect;
                craft_ui::layout::empty_cell(ui);
                [lead, button, stack, tiles(ui, true, false)]
            })
            .inner
    });
    for (what, rect) in [("button", button), ("stack", stack), ("view", view)] {
        assert!(rect.left() - lead.left() > WIDTH - rect.left() + MOST_GAP, "the even column is wider than the room left: {lead:?} {rect:?}");
        assert!(rect.right() <= WIDTH + SNAP, "the {what} ends in the grid's room: {rect:?}");
        assert!(rect.right() >= WIDTH - MOST_GAP, "the {what} fills the room left: {rect:?}");
    }
}

/// A child that fills its width in the first of two `Even` columns that the grid has no room for is as wide as the column,
/// whether it is a button, a stack, a tile grid or a stack around one: the room the other column leaves does not cap it.
#[trial]
fn a_child_that_fills_the_first_of_two_even_columns_takes_its_whole_width() {
    const WIDTH: f32 = 440.0;
    let ([button, stack, around_tiles, tiles, wide], _) = settled("two even columns", WIDTH, |ui| {
        Grid::new(&[ColumnWidth::Even; 2])
            .gap(Gap::Tight)
            .show(ui, |ui, _| {
                let button = Button::new("Fill").sizing(Sizing::FillWidth).show(ui).rect;
                let wide = Button::new(WIDE).show(ui).rect;
                let stack = Stack::new().id_salt("plain").fill_width().show(ui, |ui, _| _ = Button::new("In a stack").show(ui)).output.rect;
                craft_ui::layout::empty_cell(ui);
                let around_tiles = held_tiles(ui, Case { stack: InStack::One, ..PLAIN });
                craft_ui::layout::empty_cell(ui);
                let tiles = held_tiles(ui, PLAIN);
                craft_ui::layout::empty_cell(ui);
                [button, stack, around_tiles, tiles, wide]
            })
            .inner
    });
    assert!(wide.left() - button.left() > WIDTH / 2.0, "the first column leaves the second less than its own width: {button:?} {wide:?}");
    for (what, rect) in [("stack", stack), ("stack of tiles", around_tiles), ("tile grid", tiles)] {
        assert!((rect.left() - button.left()).abs() <= SNAP, "the {what} starts at the column's edge: {rect:?} {button:?}");
        assert!((rect.width() - button.width()).abs() <= SNAP, "the {what} is as wide as the button: {rect:?} {button:?}");
    }
}

struct PortraitTiles(f32);

impl DisplayOrder<usize> for PortraitTiles {
    fn len(&self) -> usize {
        2
    }

    fn key(&self, at: usize) -> usize {
        at
    }
}

impl ItemSource<usize> for PortraitTiles {
    fn size_hint(&self, _: usize) -> SizeHint {
        SizeHint::Aspect(self.0)
    }
}

#[trial]
fn a_fraction_of_a_point_can_remove_a_row_of_tiles() {
    assert_a_fraction_removes_a_row(false);
}

#[trial]
fn a_fraction_of_a_point_can_remove_a_row_of_tiles_in_a_stack() {
    assert_a_fraction_removes_a_row(true);
}

/// Tiles in a column a quarter of a point wider take one row fewer, directly in it or `stacked` in a fill-width stack.
fn assert_a_fraction_removes_a_row(stacked: bool) {
    let [narrow, wide] = [0.0, 0.25].map(|extra| {
        let ([tiles, next], fixture) = settled("justified tiles near a wrap threshold", ROOM, move |ui| {
            Grid::new(&[ColumnWidth::Content])
                .gap(Gap::Tight)
                .show(ui, |ui, _| {
                    let env = Env::of(ui);
                    let gap = &StyleCx::of_env(ui.ctx(), &env).tokens.space.gap;
                    let grid = TileGrid::<usize>::new("Items").justified();
                    let side = grid.cell_picture_side(ui);
                    let column = grid.column_width(ui);
                    let around = column - side - 2.0 * gap.inline;
                    let requested = column + 0.5;
                    let threshold = requested + 0.125;
                    let aspect = (threshold - 2.0 * (gap.inline + around) - gap.stack) / (2.0 * side);
                    let show = |ui: &mut Ui| {
                        let shown = TileGrid::new("Items").justified().show_items(ui, &PortraitTiles(aspect), &mut |key, _| {
                            let name = format!("Tile {key}");
                            Tile::new(name).thumb(ThumbAspect::SQUARE, |_, _| {})
                        });
                        shown.response.response.rect
                    };
                    let tiles = if stacked { Stack::new().fill_width().show(ui, |ui, _| show(ui)).inner.expect("the stack shows") } else { show(ui) };
                    let next = craft_ui::layout::place_in_flow(ui, Vec2::new(requested + extra, 16.0));
                    [tiles, next]
                })
                .inner
        });
        let [first, second] = ["Tile 0", "Tile 1"].map(|name| fixture.by_label(name).expect("the tile shows").rect);
        let side_by_side = (first.top() - second.top()).abs() < SNAP && first.right() <= second.left();
        assert_eq!(side_by_side, extra > 0.0, "the wider column fits both tiles");
        let gap = next.top() - tiles.bottom();
        assert!((0.0..MOST_GAP).contains(&gap), "the next row follows the tiles with a gap of {gap}");
        tiles.size()
    });
    assert!(wide.x > narrow.x && wide.x - narrow.x < 0.5);
    assert!(narrow.y - wide.y > MOST_GAP, "the wider column measures one fewer row");
}

#[trial]
fn a_row_of_tiles_ends_at_the_tiles_it_shows() {
    const EVEN: &[ColumnWidth] = &[ColumnWidth::Even];
    const BESIDE_FIXED: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::Fixed(60.0)];
    for case in [
        PLAIN,
        Case { wide_first: true, ..PLAIN },
        Case { popover: true, ..PLAIN },
        Case { columns: EVEN, ..PLAIN },
        Case { columns: BESIDE_FIXED, ..PLAIN },
        Case { fit: GridFit::Fixed, ..PLAIN },
    ] {
        assert_case(case);
    }
}

/// A stack that fills its width lays its tiles out across the column, as tiles shown directly in it lie.
#[trial]
fn a_row_with_a_stack_of_tiles_ends_at_the_tiles_it_shows() {
    const EVEN: &[ColumnWidth] = &[ColumnWidth::Even];
    let stacked = Case { stack: InStack::One, ..PLAIN };
    for case in [
        stacked,
        Case { wide_first: true, ..stacked },
        Case { popover: true, ..stacked },
        Case { columns: EVEN, ..stacked },
        Case { fit: GridFit::Fixed, ..stacked },
        Case { memo: true, ..stacked },
        Case { stack: InStack::Nested, ..stacked },
        Case { stack: InStack::InView, ..stacked },
    ] {
        assert_case(case);
    }
}

#[trial]
fn tiles_in_a_stack_lie_across_its_wide_header() {
    assert_rows_close("a stack with a wide header", ROOM, |ui| {
        Grid::new(&[ColumnWidth::Content])
            .gap(Gap::Tight)
            .show(ui, |ui, _| {
                let stack = Stack::new()
                    .fill_width()
                    .pad(Pad::None)
                    .header(|ui, _| {
                        Button::new(WIDE).show(ui);
                    })
                    .show(ui, |ui, _| two_tiles(&mut false, ui));
                [stack.inner.expect("the stack shows"), Button::new("After").show(ui).rect]
            })
            .inner
    });
}

/// Tiles in the header or footer of a stack lie across the column that another cell makes wider, and the stack is as high
/// as the lines of tiles it shows.
#[trial]
fn tiles_in_a_stacks_header_or_footer_lie_across_the_column() {
    for (memo, in_header) in [(false, true), (false, false), (true, true), (true, false)] {
        assert_rows_close(&format!("memo {memo}, in the header {in_header}"), ROOM, move |ui| {
            Grid::new(&[ColumnWidth::Content])
                .gap(Gap::Tight)
                .show(ui, |ui, _| {
                    let region = move |ui: &mut Ui, _: &mut BodyCx<'_>| _ = tiles(ui, memo, false);
                    let stack = Stack::new().fill_width().pad(Pad::None);
                    let stack = if in_header { stack.header(region) } else { stack.footer(region) };
                    let stack = stack.show(ui, |ui, _| _ = Button::new("Body").show(ui)).output.rect;
                    [stack, Button::new(WIDE).show(ui).rect, Button::new("After").show(ui).rect]
                })
                .inner
        });
    }
}

/// Tiles below a wider button in a stack's header are narrower than the header, which is as wide as the stack and the
/// column. They lie across the header.
#[trial]
fn tiles_below_a_wide_button_in_a_header_lie_across_it() {
    assert_rows_close("a wide button above the tiles in the header", ROOM, |ui| {
        Grid::new(&[ColumnWidth::Content])
            .gap(Gap::Tight)
            .show(ui, |ui, _| {
                let mut tiles = Rect::NOTHING;
                let stack = Stack::new().fill_width().pad(Pad::None).header(|ui, _| {
                    Button::new(WIDE).show(ui);
                    tiles = two_tiles(&mut false, ui);
                });
                let body = stack.show(ui, |ui, _| Button::new("Body").show(ui).rect).inner.expect("the stack shows");
                [tiles, body, Button::new("After").show(ui).rect]
            })
            .inner
    });
}

/// Where a container holds its tiles.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Region {
    Header,
    Footer,
    /// The footer in a column at the end edge.
    FooterBeside,
    End,
}

/// The rects of a container that fills its cell and holds the tiles in `region`, and of the button in its body.
fn tiles_in_region(ui: &mut Ui, region: Region, memo: bool) -> [Rect; 2] {
    let mut body = Rect::NOTHING;
    let content = |ui: &mut Ui, _: &mut BodyCx<'_>| body = Button::new("Body").show(ui).rect;
    let around = if region == Region::End {
        let props = ContainerProps::new().sizing(Sizing::FillWidth).end(EndRegion::new());
        TilesAtEnd { common: Common::new(), props, memo }.show(ui, content).output.rect
    } else {
        let held = |ui: &mut Ui, _: &mut BodyCx<'_>| _ = tiles(ui, memo, false);
        let stack = Stack::new().fill_width().pad(Pad::None);
        let stack = match region {
            Region::Header => stack.header(held),
            Region::Footer => stack.footer(held),
            _ => stack.footer(held).footer_beside(),
        };
        stack.show(ui, content).output.rect
    };
    [around, body]
}

/// What follows the tiles in a region of a container starts a gap after the last tile, whether the column is wider or
/// narrower than the tiles ask for, and in an `Even` column that is wider than the room beside the other one.
#[trial]
fn a_region_ends_at_the_tiles_it_shows() {
    const ONE: &[ColumnWidth] = &[ColumnWidth::Content];
    const TWO: &[ColumnWidth] = &[ColumnWidth::Even; 2];
    let regions = [Region::Header, Region::Footer, Region::FooterBeside, Region::End];
    let columns = [(ONE, WIDE), (ONE, "A button as wide as one tile and a half"), (ONE, "Go"), (TWO, WIDE)];
    let cases = regions.into_iter().flat_map(|region| [false, true].map(|memo| (region, memo)));
    for ((region, memo), (columns, name)) in cases.flat_map(|case| columns.map(|column| (case, column))) {
        for (fill_width, direction) in [(false, Direction::Ltr), (true, Direction::Ltr), (true, Direction::Rtl)] {
            let what = format!("{region:?}, memo {memo}, {} columns, {name}, fill width {fill_width}, {direction:?}", columns.len());
            let seen = Rc::new(Cell::new([Rect::NOTHING; 3]));
            let held = Rc::clone(&seen);
            let mut fixture = Fixture::new(move |ui: &mut Ui| {
                let grid = Grid::new(columns).gap(Gap::Tight);
                let grid = if fill_width { grid.fill_width() } else { grid };
                grid.show(ui, |ui, _| {
                    let [around, body] = tiles_in_region(ui, region, memo);
                    for _ in 1..columns.len() {
                        craft_ui::layout::empty_cell(ui);
                    }
                    held.set([around, body, Button::new(name).show(ui).rect]);
                });
            });
            fixture.direction(direction).room(Vec2::new(ROOM, 1200.0)).settle();
            let [around, body, next] = seen.get();
            let last = fixture.by_label("Tile 1").unwrap_or_else(|| panic!("{what}: the tile shows")).rect;
            let after = if region == Region::Header { body.top() } else { around.bottom() };
            assert!((0.0..MOST_GAP).contains(&(after - last.bottom())), "{what}: {last:?} ends a gap before {after}, in {around:?}");
            assert!((0.0..MOST_GAP).contains(&(next.top() - around.bottom())), "{what}: the next row follows: {around:?} {next:?}");
            if matches!(region, Region::Header | Region::Footer) {
                let first = fixture.by_label("Tile 0").unwrap_or_else(|| panic!("{what}: the tile shows")).rect;
                let start = if direction == Direction::Rtl { around.right() - first.right() } else { first.left() - around.left() };
                assert!((0.0..MOST_GAP).contains(&start), "{what}: the tiles start at the start edge: {first:?} {around:?}");
            }
        }
    }
}

/// An end region is as high as the tiles in it, in a container in no grid too.
#[trial]
fn an_end_region_is_as_high_as_its_tiles() {
    for sizing in [Sizing::Content, Sizing::FillWidth] {
        let ([around, next], fixture) = settled("tiles in an end region", ROOM, move |ui| {
            let props = ContainerProps::new().sizing(sizing).end(EndRegion::new());
            let around = TilesAtEnd { common: Common::new(), props, memo: false };
            let around = around.show(ui, |ui, _| _ = Button::new("Body").show(ui)).output.rect;
            Some([around, Button::new("After").show(ui).rect])
        });
        let last = fixture.by_label("Tile 1").unwrap_or_else(|| panic!("{sizing:?}: the tile shows")).rect;
        assert!((0.0..MOST_GAP).contains(&(around.bottom() - last.bottom())), "{sizing:?}: it ends at its tiles: {around:?} {last:?}");
        assert!(around.bottom() <= next.top(), "{sizing:?}: the next child starts below it: {around:?} {next:?}");
    }
}

/// The header of an indented stack wraps its tiles at the width it measured them at.
#[trial]
fn an_indented_header_ends_at_the_tiles_it_shows() {
    let ([body], fixture) = settled("tiles in an indented header", ROOM, |ui| {
        Grid::new(&[ColumnWidth::Even; 2])
            .gap(Gap::Tight)
            .show(ui, |ui, _| {
                let stack = Stack::new().fill_width().pad(Pad::None).indent(1).header(|ui, _| _ = two_tiles(&mut false, ui));
                let body = stack.show(ui, |ui, _| Button::new("Body").show(ui).rect).inner.expect("the stack shows");
                craft_ui::layout::empty_cell(ui);
                Button::new(WIDE).show(ui);
                [body]
            })
            .inner
    });
    let last = fixture.by_label("Tile 1").expect("the tile shows").rect;
    assert!((0.0..MOST_GAP).contains(&(body.top() - last.bottom())), "the body follows the last tile: {last:?} {body:?}");
}

/// A footer is as high as the tiles in it, below the body and beside it, in a stack in no grid too.
#[trial]
fn a_footer_is_as_high_as_its_tiles() {
    for (fill, beside) in [(false, false), (true, false), (true, true)] {
        let what = format!("fill {fill}, beside {beside}");
        let ([stack, next], fixture) = settled(&what, ROOM, move |ui| {
            let stack = Stack::new().pad(Pad::None).footer(|ui, _| _ = two_tiles(&mut false, ui));
            let stack = if fill { stack.fill_width() } else { stack };
            let stack = if beside { stack.footer_beside() } else { stack };
            let stack = stack.show(ui, |ui, _| _ = Button::new("Body").show(ui)).output.rect;
            Some([stack, Button::new("After").show(ui).rect])
        });
        let last = fixture.by_label("Tile 1").unwrap_or_else(|| panic!("{what}: the tile shows")).rect;
        assert!((0.0..MOST_GAP).contains(&(stack.bottom() - last.bottom())), "{what}: the stack ends at its tiles: {stack:?} {last:?}");
        assert!(stack.bottom() <= next.top(), "{what}: the next child starts below the stack: {stack:?} {next:?}");
    }
}

/// A container that fills its width, with tiles in its end region.
#[derive(Component)]
#[component(container)]
struct TilesAtEnd {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    memo: bool,
}

impl Component for TilesAtEnd {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: TilesAtEndStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for TilesAtEnd {
    fn end(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        tiles(ui, self.memo, false);
    }
}

/// A stack with a width of its own keeps its tiles to that width in a column that another cell makes wider.
#[trial]
fn a_stack_with_a_width_keeps_its_tiles_to_it_in_a_wider_column() {
    // One tile and a half.
    const CAP: u16 = 150;
    let ([tiles, wide, next], fixture) = settled("a stack with a width", ROOM, |ui| {
        Grid::new(&[ColumnWidth::Content])
            .gap(Gap::Tight)
            .show(ui, |ui, _| {
                let stack = Stack::new().fill_width().width(LeastWidth::Points(CAP)).show(ui, |ui, _| two_tiles(&mut false, ui));
                [stack.inner.expect("the stack shows"), Button::new(WIDE).show(ui).rect, Button::new("After").show(ui).rect]
            })
            .inner
    });
    let [first, second] = ["Tile 0", "Tile 1"].map(|name| fixture.by_label(name).expect("the tile shows").rect);
    assert!(wide.width() > f32::from(CAP) + SNAP, "the button makes the column wider: {wide:?}");
    assert!(tiles.width() <= f32::from(CAP) + SNAP, "the tiles keep to the stack's width: {tiles:?}");
    assert!(first.bottom() <= second.top(), "the tiles stand one under the other: {first:?} {second:?}");
    for (above, below) in [(tiles, wide), (wide, next)] {
        let gap = below.top() - above.bottom();
        assert!((0.0..MOST_GAP).contains(&gap), "a row follows the one before it a gap apart, not {gap}");
    }
}

/// The cells give a `Fill` column its width in a grid sized from its content: the tiles, directly in it or in a stack,
/// lie across that width.
#[trial]
fn tiles_in_a_fill_column_of_a_content_sized_grid_lie_across_it() {
    const FILL: &[ColumnWidth] = &[ColumnWidth::fill(1.0)];
    const BESIDE_FIXED: &[ColumnWidth] = &[ColumnWidth::fill(1.0), ColumnWidth::Fixed(60.0)];
    let fill = Case { columns: FILL, ..PLAIN };
    for case in [
        fill,
        Case { wide_first: true, ..fill },
        Case { popover: true, ..fill },
        Case { columns: BESIDE_FIXED, ..fill },
        Case { memo: true, ..fill },
        Case { stack: InStack::One, ..fill },
        Case { stack: InStack::InView, ..fill },
    ] {
        assert_case(case);
    }
}

#[trial]
fn tiles_with_a_role_width_keep_to_it_in_a_fill_column() {
    const FILL: &[ColumnWidth] = &[ColumnWidth::fill(1.0)];
    const ROLE: u16 = 150;
    let ([wide, frame], fixture) = settled("tiles with a role width", ROOM, |ui| {
        Grid::new(FILL)
            .gap(Gap::Tight)
            .show(ui, |ui, _| {
                let wide = Button::new(WIDE).show(ui).rect;
                let source = keyed(&[0_usize, 1], |key: &usize| *key);
                let grid = TileGrid::new("Items").surface(SurfaceKind::Sunken).pad(Pad::Control).sizing(Sizing::RoleWidth(LeastWidth::Points(ROLE)));
                let shown = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")).thumb(ThumbAspect::SQUARE, |_, _| {}));
                [wide, shown.response.response.rect]
            })
            .inner
    });
    assert!(wide.width() > f32::from(ROLE) + SNAP && wide.bottom() <= frame.top(), "the wider button is above the tiles: {wide:?} {frame:?}");
    let [first, second] = ["Tile 0", "Tile 1"].map(|name| fixture.by_label(name).expect("the tile shows").rect);
    assert!(first.bottom() <= second.top(), "the tiles wrap within their own width");
    for tile in [first, second] {
        assert!(tile.right() <= frame.left() + f32::from(ROLE) + SNAP, "the tile keeps to the role's width: {tile:?} in {frame:?}");
    }
}

#[trial]
fn a_grid_sweep_for_tiles_keeps_a_plain_stacks_layout() {
    const CAP: u16 = 150;
    let [(fixed, fixed_sweeps), (_, capped_sweeps), (tiles, tile_sweeps)] = [(false, true), (true, true), (true, false)].map(|(tiles, capped)| {
        let (seen, sweeps) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(0)));
        let (held, counted) = (Rc::clone(&seen), Rc::clone(&sweeps));
        let first_pass = Cell::new(None);
        let mut fixture = Fixture::new(move |ui| {
            let shown =
                Grid::new(&[ColumnWidth::Content]).gap(Gap::Tight).show(ui, |ui, _| {
                    let pass = ui.ctx().cumulative_pass_nr();
                    if is_measuring(ui.ctx()) {
                        if first_pass.get().is_none() {
                            first_pass.set(Some(pass));
                        }
                        if first_pass.get() == Some(pass) {
                            counted.set(counted.get() + 1);
                        }
                    }
                    let plain = Stack::new().id_salt("plain").fill_width().show(ui, |ui, _| {
                        let first = Button::new("First").sizing(Sizing::FillWidth).show(ui).rect;
                        let second = Button::new("Second").show(ui).rect;
                        [first, second]
                    });
                    Button::new(WIDE).show(ui);
                    let stack = Stack::new().id_salt("tiles").fill_width();
                    let stack = if capped { stack.width(LeastWidth::Points(CAP)) } else { stack };
                    stack.show(ui, |ui, _| {
                        if tiles { two_tiles(&mut false, ui) } else { craft_ui::layout::place_in_flow(ui, Vec2::new(f32::from(CAP), 20.0)) }
                    });
                    plain.inner.expect("the plain stack shows")
                });
            held.set(shown.inner);
        });
        fixture.room(Vec2::new(ROOM, 1200.0)).settle();
        (seen.get().expect("the grid shows"), sweeps.get())
    });
    assert!(fixed_sweeps > 0 && tile_sweeps > fixed_sweeps, "uncapped tiles make the grid sweep again");
    assert_eq!(capped_sweeps, fixed_sweeps, "tiles in a capped stack do not make the grid sweep again");
    for (fixed, tiles) in fixed.into_iter().zip(tiles) {
        let apart = (fixed.min - tiles.min).length().max((fixed.max - tiles.max).length());
        assert!(apart <= SNAP, "the plain stack's children keep their places: {fixed:?} {tiles:?}");
    }
}

/// Columns that do not fit beside each other stand one under the other, and the tiles lie across the grid's width.
#[trial]
fn tiles_in_a_content_sized_grid_that_stacks_its_columns_lie_across_it() {
    const PANES: &[ColumnWidth] = &[ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
    assert_rows_close("stacked columns", ROOM, |ui| {
        let shown = Grid::new(PANES).gap(Gap::Tight).show(ui, |ui, _| {
            let tiles = two_tiles(&mut false, ui);
            let wide = Stack::new().id_salt("wide").least_width(LeastWidth::Points(400));
            let wide = wide.show(ui, |ui, _| _ = Button::new("Under the tiles").show(ui)).output.rect;
            [tiles, wide, Button::new("After").show(ui).rect]
        });
        shown.inner
    });
}

/// In a grid that is given its width, a column narrower than two tiles stands the tiles of a stack one under the other,
/// and the next row starts below them.
#[trial]
fn a_narrow_column_leaves_a_stack_of_tiles_the_height_of_its_lines() {
    const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::fill(1.0)];
    for name in ["A button as wide as one tile and a half", "Go"] {
        let ([tiles, next], fixture) = settled(name, 1000.0, move |ui| {
            let shown = Grid::new(COLUMNS).gap(Gap::Tight).fill_width().show(ui, |ui, _| {
                let tiles = held_tiles(ui, Case { stack: InStack::One, ..PLAIN });
                craft_ui::layout::empty_cell(ui);
                [tiles, Button::new(name).show(ui).rect]
            });
            shown.inner
        });
        let [first, second] = ["Tile 0", "Tile 1"].map(|tile| fixture.by_label(tile).unwrap_or_else(|| panic!("{name}: {tile} shows")).rect);
        assert!(first.bottom() <= second.top(), "{name}: the tiles stand one under the other: {first:?} {second:?}");
        assert!(second.bottom() <= next.top(), "{name}: the next row starts below the tiles: {second:?} {next:?}");
        let gap = next.top() - tiles.bottom();
        assert!((0.0..MOST_GAP).contains(&gap), "{name}: the next row follows the tiles a gap apart, not {gap}");
    }
}

/// A memoized view tells the grid the width its tiles measured at, as the tiles do when they are shown directly.
#[trial]
fn a_row_of_memoized_tiles_ends_at_the_tiles_it_shows() {
    for case in [PLAIN, Case { wide_first: true, ..PLAIN }, Case { popover: true, ..PLAIN }, Case { fit: GridFit::Fixed, ..PLAIN }] {
        assert_case(Case { memo: true, ..case });
    }
}

#[trial]
fn a_row_of_tiles_in_a_horizontal_scroller_ends_at_the_tiles_it_shows() {
    for fill_width in [true, false] {
        for fit in [GridFit::Stack, GridFit::Fixed] {
            for memo in [false, true] {
                let case = Case { fit, memo, ..PLAIN };
                assert_rows_close(&format!("horizontal scroller, fill_width {fill_width}, {case:?}"), ROOM, move |ui| {
                    let stack = Stack::new().scroll(Scroll::horizontal());
                    let stack = if fill_width { stack.fill_width() } else { stack };
                    stack.show(ui, |ui, _| rows(ui, case)).inner.flatten()
                });
            }
        }
    }
}

/// A grid whose columns do not fit beside each other asks them for their least widths, and measures the tiles again
/// across the width their column then has. The text beside the tiles wraps in the room that column leaves it.
#[trial]
fn a_row_of_tiles_in_a_grid_that_asks_for_leasts_ends_at_the_tiles_it_shows() {
    const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::Content];
    assert_rows_close("beside a text that wraps", ROOM, |ui| {
        let shown = Grid::new(COLUMNS).gap(Gap::Tight).show(ui, |ui, _| {
            let wide = Button::new(WIDE).show(ui).rect;
            Button::new("Beside").show(ui);
            let tiles = two_tiles(&mut false, ui);
            Text::new("A text of a few short words beside the tiles").show(ui);
            [wide, tiles, Button::new("After").show(ui).rect]
        });
        shown.inner
    });
}

/// Memoized tiles follow a column that another cell makes wider and narrower, also back to a width they showed at
/// before: every frame shows the rows the same tiles show without the view.
#[trial]
fn memoized_tiles_follow_a_column_that_changes_its_width() {
    const BESIDE_FILL: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::fill(1.0)];
    const ALONE: &[ColumnWidth] = &[ColumnWidth::Content];
    const MIDDLE: &str = "A button as wide as one tile and a half";
    let show = |columns: &'static [ColumnWidth], memo: bool| {
        let (name, seen) = (Rc::new(Cell::new(WIDE)), Rc::new(Cell::new([Rect::NOTHING; 3])));
        let (named, held) = (Rc::clone(&name), Rc::clone(&seen));
        let mut fixture = Fixture::new(move |ui: &mut Ui| {
            Grid::new(columns).gap(Gap::Tight).show(ui, |ui, _| {
                let tiles = tiles(ui, memo, false);
                let beside = if columns.len() > 1 { Button::new("Beside").show(ui).rect } else { tiles };
                held.set([tiles, beside, Button::new(named.get()).show(ui).rect]);
            });
        });
        fixture.room(Vec2::new(480.0, 1200.0));
        [WIDE, MIDDLE, WIDE, "Go", WIDE, MIDDLE, "Go"].map(|next| {
            name.set(next);
            fixture.frame(vec![]);
            seen.get()
        })
    };
    for columns in [BESIDE_FILL, ALONE] {
        let (direct, memoized) = (show(columns, false), show(columns, true));
        assert!(direct[0][0].width() > direct[1][0].width() + SNAP, "{columns:?}: the column narrows: {direct:?}");
        for (step, (direct, memoized)) in direct.iter().zip(&memoized).enumerate() {
            for (direct, memoized) in direct.iter().zip(memoized) {
                let apart = (direct.min - memoized.min).length().max((direct.max - memoized.max).length());
                assert!(apart <= SNAP, "{columns:?}, step {step}: {memoized:?} against the direct {direct:?}");
            }
        }
    }
}

#[trial]
fn a_memoized_stack_of_tiles_follows_a_column_that_changes_width_out_of_view() {
    let show = |memo| {
        let name = Rc::new(Cell::new(WIDE));
        let seen = Rc::new(Cell::new(None));
        let (named, held) = (Rc::clone(&name), Rc::clone(&seen));
        let mut fixture = Fixture::new(move |ui: &mut Ui| {
            let scroller = Stack::new().id_salt("scroller").fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
                let grid = Grid::new(&[ColumnWidth::Content]).gap(Gap::Tight).show(ui, |ui, _| {
                    let stack = |_: &mut (), ui: &mut Ui| held_tiles(ui, Case { stack: InStack::One, ..PLAIN });
                    let tiles = if memo { MemoView::new("stack", (), stack).show(ui) } else { Some(stack(&mut (), ui)) };
                    (tiles, Button::new(named.get()).show(ui).rect)
                });
                craft_ui::layout::place_in_flow(ui, Vec2::new(20.0, 1200.0));
                grid.inner
            });
            held.set(scroller.inner.flatten().map(|(tiles, button)| (tiles, button, scroller.output.rect)));
        });
        let shown = || seen.get().expect("the grid shows");
        let visible = |fixture: &Fixture| {
            let (tiles, button, view) = shown();
            let tiles = tiles.expect("the stack is in view");
            assert!(view.contains_rect(tiles), "the stack fits in the view: {tiles:?} {view:?}");
            let [first, second] = ["Tile 0", "Tile 1"].map(|name| fixture.by_label(name).expect("the tile shows").rect);
            [tiles, button, first, second]
        };
        fixture.room(Vec2::new(ROOM, 480.0)).settle();
        let before = visible(&fixture);
        fixture.frame(vec![pointer::moved(shown().2.center())]);
        fixture.frame(vec![pointer::wheel(-1000.0)]).settle();
        let out_of_view = || {
            let (tiles, button, view) = shown();
            assert!(tiles.is_none_or(|tiles| tiles.bottom() <= view.top()), "the tiles scroll above the view: {tiles:?} {view:?}");
            button
        };
        let wide = out_of_view();
        assert_eq!(shown().0.is_none(), memo, "a view out of view does not run");
        name.set("Go");
        fixture.settle();
        assert!(out_of_view().width() < wide.width() - SNAP, "the button narrows while the tiles are out of view");
        fixture.frame(vec![pointer::wheel(2000.0)]).settle();
        let after = visible(&fixture);
        assert!(after[0].width() < before[0].width() - SNAP, "the tiles return in a narrower column: {before:?} {after:?}");
        [before, after]
    };
    for (direct, memoized) in show(false).into_iter().zip(show(true)) {
        for (direct, memoized) in direct.into_iter().zip(memoized) {
            let apart = (direct.min - memoized.min).length().max((direct.max - memoized.max).length());
            assert!(apart <= SNAP, "the stack shows in the same place: {direct:?} {memoized:?}");
        }
    }
}

/// The fill column starts after the tiles and fits in the grid's room.
#[trial]
fn tiles_beside_a_fill_column_keep_to_their_own_column() {
    const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::fill(1.0)];
    let modes = [false, true].into_iter().flat_map(|memo| [false, true].map(|fill_width| (memo, fill_width)));
    for (memo, fill_width) in modes {
        for name in ["Go", WIDE] {
            let what = format!("memo {memo}, fill width {fill_width}, above {name}");
            let ([tiles, beside, below], mut fixture) = settled(&what, ROOM, move |ui| {
                let shown = Grid::new(COLUMNS).gap(Gap::Tight).show(ui, |ui, _| {
                    let tiles = tiles(ui, memo, fill_width);
                    let beside = Button::new("Beside").show(ui).rect;
                    [tiles, beside, Button::new(name).show(ui).rect]
                });
                shown.inner
            });
            let tile = fixture.by_label("Tile 0").unwrap_or_else(|| panic!("{what}: a tile shows")).rect;
            let widest = if name == WIDE { below.width() } else { tile.width() + MOST_GAP };
            assert!(tiles.width() <= widest + 1.0, "{what}: the tiles are as wide as their column: {tiles:?} {below:?}");
            let gap = beside.left() - tiles.right();
            assert!((0.0..MOST_GAP).contains(&gap), "{what}: the next column starts a gap after the tiles, not {gap}");
            assert!(beside.right() <= ROOM, "{what}: the next column ends in the room: {beside:?}");
            fixture.frame(vec![pointer::moved(tile.center())]);
            // A memoized view runs while the hover animates, and its grid measures it in those frames.
            let runs = last_pass_measuring_runs(fixture.ctx());
            assert!(memo || runs.is_empty(), "{what}: a hovered frame measures nothing: {runs:?}");
            let hovered = fixture.by_label("Beside").unwrap_or_else(|| panic!("{what}: the next column shows")).rect;
            assert!((hovered.left() - beside.left()).abs() < 1.0, "{what}: the next column stays under a hover: {beside:?} {hovered:?}");
        }
    }
}
