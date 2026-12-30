//! `Grid::striped`: the band under every second row.

use craft_behavior::ColumnWidth;
use craft_ui::buttons::Link;
use craft_ui::contract::{Bind, Gap, Scroll, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout::{GridFit, empty_cell};
use craft_ui::layout_components::{Grid, Stack};
use craft_ui::runtime::env::{Direction, with_env};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Rect, Shape, Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

static COLUMNS: [ColumnWidth; 2] = [ColumnWidth::fill(1.0), ColumnWidth::Content];

/// Half a pixel at the scales the box runs.
const SLACK: f32 = 0.5;

type Rects = Rc<RefCell<Vec<Rect>>>;

/// What a pass painted and placed: the filled rects of the grid's bands, and the rects of its cells and of itself.
struct Seen {
    bands: Vec<Rect>,
    cells: Vec<Rect>,
    grid: Rect,
}

impl Seen {
    fn dump(&self) -> String {
        format!("bands {:?}, cells {:?}, grid {:?}", self.bands, self.cells, self.grid)
    }
}

/// Shows `rows` rows of a link and a number under `grid`, the second row two lines high, in a room `width` wide.
fn rows_of(grid: impl Fn() -> Grid + 'static, rows: usize, width: f32, scale: f32, direction: Direction) -> Seen {
    let (cells, whole): (Rects, Rects) = Default::default();
    let (seen, outer) = (cells.clone(), whole.clone());
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |env| env.direction = Some(direction),
            |ui| {
                seen.borrow_mut().clear();
                let shown = grid().show(ui, |ui, _| {
                    for row in 0..rows {
                        let name = if row == 1 { "One\nand more".to_owned() } else { format!("Name {row}") };
                        let link = Link::new(name).show(ui).rect;
                        let count = Text::new(format!("{row}00")).show(ui).rect;
                        seen.borrow_mut().extend([link, count]);
                    }
                });
                *outer.borrow_mut() = vec![shown.output.rect];
            },
        );
    });
    fixture.pixels_per_point(scale).room(Vec2::new(width, 600.0)).settle();
    let shapes = fixture.frame_shapes();
    Seen { bands: bands(&shapes), cells: cells.take(), grid: whole.borrow()[0] }
}

/// The filled rects among `shapes`: a grid of texts paints no other.
fn bands(shapes: &[Shape]) -> Vec<Rect> {
    shapes
        .iter()
        .flat_map(|shape| match shape {
            Shape::Vec(inner) => bands(inner),
            Shape::Rect(rect) if rect.fill.a() > 0 => vec![rect.rect],
            _ => Vec::new(),
        })
        .collect()
}

fn striped() -> Grid {
    Grid::new(&COLUMNS).striped(true).fill_width()
}

fn hits(band: Rect, cell: &Rect) -> bool {
    band.intersects(cell.shrink(SLACK))
}

#[trial]
fn a_grid_paints_no_band_unless_asked() {
    let plain = rows_of(|| Grid::new(&COLUMNS).fill_width(), 4, 400.0, 1.0, Direction::Ltr);
    assert!(plain.bands.is_empty(), "{}", plain.dump());
    let one = rows_of(striped, 1, 400.0, 1.0, Direction::Ltr);
    assert!(one.bands.is_empty(), "the first row lies on no band: {}", one.dump());
}

/// Every second row lies whole on a band of its own that spans the grid, and no other row touches one.
#[trial]
fn every_second_row_lies_on_a_band_across_the_grid() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for gap in [Gap::None, Gap::Tight, Gap::Section] {
                let seen = rows_of(move || striped().gap(gap), 5, 400.0, scale, direction);
                let at = format!("{direction:?} {scale} {gap:?}: {}", seen.dump());
                assert_eq!(seen.bands.len(), 2, "{at}");
                for (row, cells) in seen.cells.chunks(2).enumerate() {
                    for (index, band) in seen.bands.iter().enumerate() {
                        let own = row == 2 * index + 1;
                        assert!(
                            cells.iter().all(|cell| if own { band.expand(SLACK).contains_rect(*cell) } else { !hits(*band, cell) }),
                            "row {row}: {at}"
                        );
                    }
                }
                for band in &seen.bands {
                    assert!((band.width() - seen.grid.width()).abs() <= SLACK && seen.grid.expand(SLACK).contains_rect(*band), "{at}");
                }
            }
        }
    }
}

/// The last band stays inside a grid with an even number of rows, as far past its cells as any other.
#[trial]
fn the_last_band_ends_with_the_grid() {
    let seen = rows_of(|| striped().gap(Gap::Section), 4, 400.0, 1.0, Direction::Ltr);
    let last = seen.bands[1];
    assert!((last.bottom() - seen.grid.bottom()).abs() <= SLACK, "{}", seen.dump());
    let (above, below) = (seen.cells[6].top() - last.top(), last.bottom() - seen.cells[6].bottom());
    assert!(above > 0.0 && (above - below).abs() <= SLACK, "{}", seen.dump());
}

/// A grid too narrow for its columns stacks its cells, and one that keeps them overflows: a band still holds the cells
/// of one row, and only those.
#[trial]
fn a_band_holds_its_whole_row_in_a_narrow_grid() {
    static WORDS: [ColumnWidth; 2] = [ColumnWidth::Content, ColumnWidth::Content];
    for fit in [GridFit::Stack, GridFit::Fixed] {
        let seen = rows_of(move || Grid::new(&WORDS).striped(true).gap(Gap::Row).fit(fit), 5, 60.0, 1.0, Direction::Ltr);
        assert_eq!(seen.bands.len(), 2, "{fit:?}: {}", seen.dump());
        let stacked = seen.cells[1].top() >= seen.cells[0].bottom();
        assert_eq!(stacked, fit == GridFit::Stack, "{}", seen.dump());
        for (row, cells) in seen.cells.chunks(2).enumerate() {
            for cell in cells {
                let on: Vec<usize> = (0..2).filter(|band| hits(seen.bands[*band], cell)).collect();
                let own: Vec<usize> = if row % 2 == 1 { vec![row / 2] } else { Vec::new() };
                assert_eq!(on, own, "{fit:?} row {row}: {}", seen.dump());
                let whole = own.iter().all(|band| seen.bands[*band].expand(SLACK).contains_rect(*cell));
                assert!(whole, "{fit:?} row {row} is cut: {}", seen.dump());
            }
        }
    }
}

/// Bands follow the rows as they come, go and grow, in a scrolling stack too.
#[trial]
fn bands_follow_the_rows_of_a_scrolling_grid() {
    let (rows, cells): (Rc<RefCell<usize>>, Rects) = Default::default();
    let (count, seen) = (rows.clone(), cells.clone());
    let mut fixture = Fixture::new(move |ui: &mut Ui| {
        seen.borrow_mut().clear();
        Stack::new().scroll(Scroll::vertical()).fill().show(ui, |ui, _| {
            striped().show(ui, |ui, _| {
                for row in 0..*count.borrow() {
                    match row % 3 {
                        0 => empty_cell(ui),
                        1 => drop(NumberField::new("Count", Bind::given(Some(1.0))).show(ui)),
                        _ => drop(Text::new("Text").show(ui)),
                    }
                    let last = Text::new(format!("{row}")).show(ui).rect;
                    seen.borrow_mut().push(last);
                }
            });
        });
    });
    fixture.room(Vec2::new(300.0, 200.0));
    for shown in [2, 7, 0, 3] {
        *rows.borrow_mut() = shown;
        fixture.settle();
        let wide = |band: &Rect| band.width() > 200.0;
        let bands: Vec<Rect> = bands(&fixture.frame_shapes()).into_iter().filter(wide).collect();
        let cells = cells.borrow();
        let on = |cell: &Rect| bands.iter().any(|band| band.expand(SLACK).contains_rect(*cell));
        let held: Vec<bool> = cells.iter().map(on).collect();
        let wanted: Vec<bool> = (0..shown).map(|row| row % 2 == 1).collect();
        assert_eq!(held, wanted, "{shown} rows: bands {bands:?}, cells {cells:?}");
    }
}

/// The text at either end of a row keeps clear of the band's edge, whatever the gap between the columns.
#[trial]
fn the_cells_keep_clear_of_the_ends_of_a_band() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let seen = rows_of(|| striped().gap(Gap::None), 2, 400.0, 1.0, direction);
        let (band, link, count) = (seen.bands[0], seen.cells[2], seen.cells[3]);
        let (first, last) = if direction == Direction::Rtl { (count, link) } else { (link, count) };
        assert!(first.left() > band.left() + 1.0 && last.right() < band.right() - 1.0, "{direction:?}: {}", seen.dump());
    }
}

/// A table with no rows takes no room, striped or not.
#[trial]
fn a_striped_grid_with_no_cells_takes_no_room() {
    let empty = rows_of(|| Grid::new(&COLUMNS).striped(true), 0, 400.0, 1.0, Direction::Ltr);
    assert!(empty.grid.size() == Vec2::ZERO && empty.bands.is_empty(), "{}", empty.dump());
}

/// Columns of no width still take the height of their rows, so what follows a striped grid lies under it.
#[trial]
fn a_striped_grid_with_columns_of_no_width_keeps_its_rows_height() {
    static NO_WIDTH: [ColumnWidth; 2] = [ColumnWidth::Fixed(0.0), ColumnWidth::Fixed(0.0)];
    let below = |stripes: bool| {
        let rects = Rects::default();
        let seen = rects.clone();
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().gap(Gap::None).show(ui, |ui, _| {
                Grid::new(&NO_WIDTH).striped(stripes).show(ui, |ui, _| {
                    for _ in 0..4 {
                        ui.allocate_space(Vec2::new(0.0, 20.0));
                    }
                });
                *seen.borrow_mut() = vec![Text::new("Below").show(ui).rect];
            });
        });
        fixture.room(Vec2::new(400.0, 600.0)).settle();
        rects.borrow()[0].top()
    };
    let (plain, striped) = (below(false), below(true));
    assert!(plain >= 40.0 && striped >= plain, "under a plain grid at {plain}, under a striped one at {striped}");
}
