//! A tile grid in a `Content` or `Even` column of a `Grid` shows across the column, so its row is as high as the lines
//! of tiles it shows there.

use craft_behavior::{ColumnWidth, keyed};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Gap, MemoView, Pad, Props as _, Scroll, Show as _, ShowCollection as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout::GridFit;
use craft_ui::layout_components::{Grid, Stack};
use craft_ui::list::ThumbAspect;
use craft_ui::popover::Popover;
use craft_ui::style::SurfaceKind;
use craft_ui::testing::{Fixture, last_pass_measuring_runs, pointer, trial};
use craft_ui::tile_grid::{Tile, TileGrid};
use egui::{Rect, Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const SNAP: f32 = 1.0;
/// More than the gap between two rows or columns.
const MOST_GAP: f32 = 20.0;
/// Wider than two tiles.
const WIDE: &str = "A button with a name that is wider than two of the tiles beside it";

/// How a grid of three rows holds its tiles.
#[derive(Clone, Copy, Debug)]
struct Case {
    columns: &'static [ColumnWidth],
    fit: GridFit,
    /// The tiles are in a memoized view of their own.
    memo: bool,
    /// The wide button comes before the tiles.
    wide_first: bool,
    popover: bool,
}

const PLAIN: Case = Case { columns: &[ColumnWidth::Content], fit: GridFit::Stack, memo: false, wide_first: false, popover: false };

fn two_tiles(_: &mut (), ui: &mut Ui) -> Rect {
    let keys = [0_usize, 1];
    let source = keyed(&keys, |key: &usize| *key);
    let grid = TileGrid::new("Items").surface(SurfaceKind::Sunken).pad(Pad::Control);
    let shown = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")).thumb(ThumbAspect::SQUARE, |_, _| {}));
    shown.response.response.rect
}

fn tiles(ui: &mut Ui, memo: bool) -> Rect {
    if memo { MemoView::new("tiles", (), two_tiles).show(ui).expect("the tiles are in view") } else { two_tiles(&mut (), ui) }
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
                tiles(ui, case.memo)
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
fn settled<const N: usize>(what: &str, show: impl Fn(&mut Ui) -> Option<[Rect; N]> + 'static) -> ([Rect; N], Fixture) {
    let seen = Rc::new(Cell::new(None));
    let held = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui: &mut Ui| held.set(show(ui)));
    fixture.room(Vec2::new(480.0, 1200.0)).settle();
    let runs = last_pass_measuring_runs(fixture.ctx());
    assert!(runs.is_empty(), "{what}: a settled frame measures nothing: {runs:?}");
    (seen.get().unwrap_or_else(|| panic!("{what}: the grid shows")), fixture)
}

/// The tiles of the three rows `show` returns stand side by side, and the rows follow each other a gap apart.
fn assert_rows_close(what: &str, show: impl Fn(&mut Ui) -> Option<[Rect; 3]> + 'static) {
    let (rows, fixture) = settled(what, show);
    let [first, second] = ["Tile 0", "Tile 1"].map(|name| fixture.by_label(name).unwrap_or_else(|| panic!("{what}: {name} shows")).rect);
    assert!((first.top() - second.top()).abs() < 1.0 && first.right() <= second.left(), "{what}: the tiles stand side by side");
    for pair in rows.windows(2) {
        let gap = pair[1].top() - pair[0].bottom();
        assert!((0.0..MOST_GAP).contains(&gap), "{what}: a row follows the one before it a gap apart, not {gap}: {rows:?}");
    }
}

fn assert_case(case: Case) {
    assert_rows_close(&format!("{case:?}"), move |ui| {
        if case.popover { Popover::new("Rows", Bind::given(true)).show(ui, |ui, _| rows(ui, case)).inner.flatten() } else { rows(ui, case) }
    });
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
                assert_rows_close(&format!("horizontal scroller, fill_width {fill_width}, {case:?}"), move |ui| {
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
    assert_rows_close("beside a text that wraps", |ui| {
        let shown = Grid::new(COLUMNS).gap(Gap::Tight).show(ui, |ui, _| {
            let wide = Button::new(WIDE).show(ui).rect;
            Button::new("Beside").show(ui);
            let tiles = two_tiles(&mut (), ui);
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
                let tiles = tiles(ui, memo);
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

/// The tiles show across their own column and no wider, so the fill column beside it starts after it. Regression: they
/// took the room the fill column did not declare, and the cells beside them ended past the grid's room.
#[trial]
fn tiles_beside_a_fill_column_keep_to_their_own_column() {
    const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::fill(1.0)];
    for memo in [false, true] {
        for name in ["Go", WIDE] {
            let what = format!("memo {memo}, above {name}");
            let ([tiles, beside, below], mut fixture) = settled(&what, move |ui| {
                let shown = Grid::new(COLUMNS).gap(Gap::Tight).show(ui, |ui, _| {
                    let tiles = tiles(ui, memo);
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
            assert!(beside.right() <= 480.0, "{what}: the next column ends in the room: {beside:?}");
            // The hovered tiles run again in a frame that measures nothing.
            fixture.frame(vec![pointer::moved(tile.center())]);
            let hovered = fixture.by_label("Beside").unwrap_or_else(|| panic!("{what}: the next column shows")).rect;
            assert!((hovered.left() - beside.left()).abs() < 1.0, "{what}: the next column stays under a hover: {beside:?} {hovered:?}");
        }
    }
}
