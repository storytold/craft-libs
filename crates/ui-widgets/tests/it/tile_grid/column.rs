//! A tile grid in a column sized from its content shows across the column, so it measures its lines of tiles there: the
//! column ends at its last child, with no room left for lines the tiles do not take.

use craft_behavior::{ColumnWidth, keyed};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Gap, LeastWidth, Pad, Props as _, Show as _, ShowCollection as _, ShowContainer as _};
use craft_ui::layout_components::{Grid, Stack};
use craft_ui::list::ThumbAspect;
use craft_ui::popover::Popover;
use craft_ui::style::SurfaceKind;
use craft_ui::testing::{Fixture, trial};
use craft_ui::tile_grid::{Tile, TileGrid};
use egui::{Rect, Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const SNAP: f32 = 1.0;
/// Wider than two tiles.
const WIDE: &str = "A button with a name that is wider than two of the tiles above it";

/// Where a pane, its tiles and the button under them lie.
#[derive(Clone, Copy)]
struct Pane {
    all: Rect,
    tiles: Rect,
    button: Rect,
}

/// A content-sized stack of two tiles, `rows` lines high when given, over a wide button.
fn pane(ui: &mut Ui, rows: Option<u16>) -> Option<Pane> {
    let shown = Stack::new().id_salt("pane").show(ui, |ui, _| {
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        let mut grid = TileGrid::new("Items").surface(SurfaceKind::Sunken).pad(Pad::Control);
        if let Some(rows) = rows {
            grid = grid.min_rows(rows).max_rows(rows);
        }
        let shown = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")).thumb(ThumbAspect::SQUARE, |_, _| {}));
        let button = Button::new(WIDE).show(ui).rect;
        (shown.response.response.rect, button)
    });
    shown.inner.map(|(tiles, button)| Pane { all: shown.output.rect, tiles, button })
}

/// The last pane `show` drew in a room 480 points wide, and the fixture that shows it.
fn shown(show: impl Fn(&mut Ui, &Cell<Option<Pane>>) + 'static) -> (Pane, Fixture) {
    let seen = Rc::new(Cell::new(None));
    let held = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| show(ui, &held));
    fixture.room(Vec2::new(480.0, 1200.0)).settle();
    (seen.get().expect("the pane shows"), fixture)
}

/// The tiles share one line of the pane, and the pane ends at its button.
fn assert_whole(pane: Pane, fixture: &Fixture, place: &str) {
    let [first, second] = ["Tile 0", "Tile 1"].map(|name| fixture.by_label(name).unwrap_or_else(|| panic!("{name} shows")).rect);
    assert!((first.top() - second.top()).abs() < SNAP && first.right() <= second.left(), "{place}: the tiles stand side by side");
    assert!(pane.tiles.width() > pane.button.width() - SNAP, "{place}: the tiles show across the pane: {:?} {:?}", pane.tiles, pane.button);
    let left = pane.all.bottom() - pane.button.bottom();
    assert!(left.abs() < SNAP, "{place}: the pane ends at its last child, {left} points are left");
}

#[trial]
fn a_column_of_tiles_ends_at_its_last_child() {
    const CELL: &[ColumnWidth] = &[ColumnWidth::fill(1.0)];
    for rows in [None, Some(4)] {
        let (cell, fixture) = shown(move |ui, seen| {
            Grid::new(CELL).gap(Gap::Section).fill_width().show(ui, |ui, _| seen.set(pane(ui, rows)));
        });
        assert_whole(cell, &fixture, "in a grid's cell");
        let (popover, fixture) = shown(move |ui, seen| {
            Popover::new("Column", Bind::given(true)).show(ui, |ui, _| seen.set(pane(ui, rows)));
        });
        assert_whole(popover, &fixture, "in a popover");
    }
}

/// Two panes that do not fit beside each other stand one under the other, a gap apart.
#[trial]
fn stacked_panes_of_a_grid_stand_a_gap_apart() {
    const PANES: &[ColumnWidth] = &[ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
    let below = Rc::new(Cell::new(Rect::NOTHING));
    let held = Rc::clone(&below);
    let (first, fixture) = shown(move |ui, seen| {
        Grid::new(PANES).gap(Gap::Tight).fill_width().show(ui, |ui, _| {
            seen.set(pane(ui, Some(4)));
            let second = Stack::new().id_salt("second").least_width(LeastWidth::Points(400));
            let second = second.show(ui, |ui, _| _ = Button::new("Under the tiles").show(ui));
            held.set(second.output.rect);
        });
    });
    assert_whole(first, &fixture, "over another pane");
    let gap = below.get().top() - first.button.bottom();
    assert!((0.0..20.0).contains(&gap), "the second pane follows the first: {gap}");
}
