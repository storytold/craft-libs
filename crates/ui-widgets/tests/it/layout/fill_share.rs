//! Along a container's main axis, a child that fills takes the room its siblings leave, those drawn before it and
//! those drawn after it.

use craft_behavior::ColumnWidth;
use craft_ui::buttons::Button;
use craft_ui::contract::{BodyCx, Gap, Show as _, ShowContainer as _};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const TOLERANCE: f32 = 0.5;
static PANES: [ColumnWidth; 2] = [ColumnWidth::fill(0.5), ColumnWidth::fill(0.5)];

#[trial]
fn a_fill_child_leaves_room_for_later_siblings() {
    const ROOM: Vec2 = Vec2::new(400.0, 400.0);
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let stack = Stack::new().fill().show(ui, |ui, _| {
            let grid = Grid::new(&PANES).fill().show(ui, |ui, _| {
                Stack::new().fill().show(ui, |ui, _| {
                    let _ = Button::new("Table").show(ui);
                });
                Stack::new().fill().show(ui, |ui, _| {
                    let _ = Button::new("Detail").show(ui);
                });
            });
            let pane = Stack::new().show(ui, |ui, _| {
                let _ = Button::new("Keyboard one").show(ui);
                let _ = Button::new("Keyboard two").show(ui);
            });
            (grid.output.rect, pane.output.rect)
        });
        if let Some((grid, pane)) = stack.inner {
            out.set((stack.output.rect, grid, pane));
        }
    });
    fixture.room(ROOM).settle();
    let (stack, grid, pane) = seen.get();
    let dump = format!("stack {stack:?}, grid {grid:?}, pane {pane:?}");
    assert!(pane.height() > 0.0 && stack.contains_rect(pane.shrink(TOLERANCE)), "the pane is inside the stack: {dump}");
    let gap = pane.min.y - grid.max.y;
    assert!(gap >= -TOLERANCE, "the pane starts after the grid: {dump}");
    assert!((grid.height() + gap + pane.height() - stack.height()).abs() <= TOLERANCE, "the grid takes what the pane leaves: {dump}");
}

/// Every filling child of a `Row` stays within the row's height: the Comparison View's two pictures, a row shown at
/// the body of a stack with a footer, each fit a cell as tall as that body.
#[trial]
fn every_fill_child_of_a_row_stays_within_the_rows_height() {
    const ROOM: Vec2 = Vec2::new(600.0, 400.0);
    let seen = Rc::new(Cell::new((Rect::NOTHING, [Rect::NOTHING; 3])));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let out = Rc::clone(&out);
        let area = ui.max_rect();
        let bar = |ui: &mut egui::Ui, _: &mut BodyCx<'_>| {
            let _ = Button::new("Bar").show(ui);
        };
        Stack::new().fill().footer(bar).show_at(ui, area, |ui, body| {
            let cells = Cell::new([Rect::NOTHING; 3]);
            let row = Row::new().fill().gap(Gap::Tight).show_at(ui, body.rect, |ui, _| {
                for n in 0..3 {
                    Stack::new().fill().show(ui, |_, cell| {
                        let mut all = cells.get();
                        all[n] = cell.rect;
                        cells.set(all);
                    });
                }
            });
            if !ui.is_sizing_pass() {
                out.set((row.output.rect, cells.get()));
            }
        });
    });
    fixture.room(ROOM).settle();
    let (row, cells) = seen.get();
    assert!(row.height() > 0.0, "the row showed: {row:?}");
    for (n, cell) in cells.iter().enumerate() {
        assert!(cell.height() > 0.0, "cell {n} showed: {cells:?}");
        let inside = cell.top() >= row.top() - TOLERANCE && cell.bottom() <= row.bottom() + TOLERANCE;
        assert!(inside, "cell {n} {cell:?} stays within the row {row:?}: {cells:?}");
    }
}

/// A grid is as wide as its columns when a later row widens one: the cells of the rows above moved over with it, so a
/// grid as wide as they first reached cut its last column (Page Setup's right-hand margins, with a long Gutter label).
#[trial]
fn a_grid_takes_the_column_a_later_row_widened() {
    use craft_ui::contract::{Show as _, ShowContainer as _};
    use craft_ui::testing::Frames;
    use craft_ui::testing::layout::{Block, in_region};

    const TWO: &[craft_behavior::ColumnWidth] = &[craft_behavior::ColumnWidth::Content; 2];
    let mut frames = Frames::new();
    let (mut grid, mut last) = (egui::Rect::NOTHING, egui::Rect::NOTHING);
    for _ in 0..4 {
        frames.frame(vec![], |ui| {
            in_region(ui, egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(400.0, 200.0)), |ui| {
                let out = craft_ui::layout_components::Grid::new(TWO).show(ui, |ui, _| {
                    Block::new(egui::vec2(30.0, 20.0)).show(ui);
                    last = Block::new(egui::vec2(60.0, 20.0)).show(ui).rect;
                    Block::new(egui::vec2(90.0, 20.0)).show(ui);
                });
                grid = out.output.rect;
            });
        });
    }
    assert!(last.min.x >= 100.0, "the wide cell moves the second column over: {last:?}");
    assert!(grid.max.x + 0.5 >= last.max.x, "the grid reaches past its last column: {grid:?}, {last:?}");
}
