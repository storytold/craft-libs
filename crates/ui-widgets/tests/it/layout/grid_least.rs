//! The columns of a grid keep their least: a column whose content takes the room it is offered (wrapping text, a
//! picture) leaves the others theirs, and a grid whose columns do not fit even at their least lays its cells out one
//! under another. A picture takes the width it is given; a check box with its label after it takes the two's width.

use craft_behavior::{ColumnKey, ColumnWidth, Mixed, keyed};
use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, ColumnSpec, Entry, MemoView, Props as _, Scroll, Show as _, ShowCollection as _, ShowContainer as _, Sizing};
use craft_ui::display::Text;
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::list::ListRow;
use craft_ui::pickers::{ComboBox, Select};
use craft_ui::popover::Popover;
use craft_ui::runtime::env::{Direction, with_env};
use craft_ui::table::Table;
use craft_ui::testing::layout::Block;
use craft_ui::testing::{Fixture, Frames, MemoRun, last_pass_memo_runs, shrink_least_runs, trial};
use craft_ui::text::{NumberField, TextField};
use craft_ui::value_drag::PointPicker;
use egui::{Rect, Ui, Vec2};
use std::cell::Cell;

const SNAP: f32 = 1.0;
const LONG: &str = "A sentence that wraps at whatever width its column is offered, however wide that is";
const OTHER: &str = "A second sentence that is long enough to wrap in the column beside the first one";
const WORD: &str = "Brightness";
const HALVES: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::Content];
const SIDE_AND_MAIN: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::fill(1.0)];

/// Shows `ui` in a stack `width` wide for a few frames.
fn in_room(width: f32, mut ui_fn: impl FnMut(&mut Ui)) -> Frames {
    let mut frames = Frames::new();
    frames.idle(4, |ui| {
        let rect = Rect::from_min_size(ui.available_rect_before_wrap().min, Vec2::new(width, 600.0));
        Stack::new().fill().show_at(ui, rect, |ui, _| ui_fn(ui));
    });
    frames
}

/// The rects of the two cells of a grid over `columns`: `first` in the first, a single word in the second.
fn cells(columns: &'static [ColumnWidth], width: f32, first: &'static str) -> (Rect, Rect, Frames) {
    let seen = Cell::new((Rect::NOTHING, Rect::NOTHING));
    let frames = in_room(width, |ui| {
        Grid::new(columns).show(ui, |ui, _| {
            let a = Text::new(first).show(ui).rect;
            let b = Text::new(WORD).show(ui).rect;
            seen.set((a, b));
        });
    });
    let (a, b) = seen.get();
    (a, b, frames)
}

/// The width of `WORD` on one line.
fn word_width() -> f32 {
    let seen = Cell::new(0.0);
    let _ = in_room(800.0, |ui| seen.set(Text::new(WORD).show(ui).rect.width()));
    seen.get()
}

#[trial]
fn a_column_that_takes_its_room_leaves_the_next_column_its_least() {
    let word = word_width();
    for columns in [HALVES, SIDE_AND_MAIN] {
        let (wrap, next, frames) = cells(columns, 400.0, LONG);
        assert!(next.width() >= word - SNAP, "the second column keeps its widest word");
        assert!(wrap.right() <= next.left() + SNAP, "the wrapping column ends before the next one starts");
        assert!(next.right() <= 400.0 + SNAP, "both columns fit the room");
        assert!(shrink_least_runs(&frames.ctx).iter().all(|(_, count)| *count == 1), "a short grid asks its columns once a run");
    }
}

/// A fill column that gives way takes less than its content asks for, so the grid stays on one row where the same grid
/// with a plain fill column stacks its cells.
#[trial]
fn a_giving_way_column_does_not_stack_the_grid() {
    const PLAIN: &[ColumnWidth] = &[ColumnWidth::fill(1.0), ColumnWidth::Content];
    const GIVING: &[ColumnWidth] = &[ColumnWidth::fill(1.0).giving_way(), ColumnWidth::Content];
    const UNBREAKABLE: &str = "Incomprehensibilities";
    let room = word_width() * 1.5;
    let (wide, word, _) = cells(PLAIN, room, UNBREAKABLE);
    assert!(word.top() >= wide.bottom() - SNAP, "the two leasts do not fit the room: {wide:?} {word:?}");
    let (wide, word, _) = cells(GIVING, room, UNBREAKABLE);
    assert!(word.top() < wide.bottom() && word.left() > wide.left(), "the cells are on one row: {wide:?} {word:?}");
    assert!(word.right() <= room + SNAP, "the other column keeps its place in the room: {word:?}");
}

#[trial]
fn a_fill_column_with_a_least_keeps_it_where_its_share_is_less() {
    const SIDEBAR: f32 = 200.0;
    const SIDEBAR_AND_PAGE: &[ColumnWidth] = &[ColumnWidth::fill_at_least(1.0, SIDEBAR), ColumnWidth::fill(4.0)];
    // The page column's word starts where the sidebar column ends.
    let (side, page, _) = cells(SIDEBAR_AND_PAGE, 600.0, "Start");
    assert!(page.left() - side.left() >= SIDEBAR - SNAP, "the sidebar keeps its least where its share by weight is narrower");
    assert!(page.right() <= 600.0 + SNAP, "the other fill column takes what is left, inside the room");
    let (wide_side, wide_page, _) = cells(SIDEBAR_AND_PAGE, 1500.0, "Start");
    assert!(wide_page.left() - wide_side.left() > SIDEBAR + SNAP, "in a wide room the sidebar takes its share by weight");
}

#[trial]
fn a_grid_that_fits_asks_no_column_for_its_least() {
    let (_, _, frames) = cells(HALVES, 400.0, "Exposure");
    assert!(shrink_least_runs(&frames.ctx).is_empty(), "a grid whose columns fit measures once");
}

#[trial]
fn a_grid_whose_columns_do_not_fit_at_their_least_stacks_them() {
    let word = word_width();
    let room = word * 1.5;
    let (first, second, _) = cells(HALVES, room, WORD);
    assert!(second.top() >= first.bottom() - SNAP, "the second cell goes under the first");
    assert!(first.right() <= room + SNAP && second.right() <= room + SNAP, "no cell runs past the room");
}

/// Two fill columns with a declared least stand beside each other where both leasts and the gap fit the room, and stack
/// where they do not, though the fields in them would take less: fields that fill their columns, which narrow when the
/// grid asks for their least, and fields of their own width, which fit their shares. Regression: the grid counted the
/// fields alone, kept both columns at their declared least and ran the second one past the room.
#[trial]
fn fill_columns_whose_declared_leasts_do_not_fit_stack() {
    const LEAST: f32 = 170.0;
    const PAIR: &[ColumnWidth] = &[ColumnWidth::fill_at_least(1.0, LEAST), ColumnWidth::fill_at_least(1.0, LEAST)];
    let fields = |room: f32, fill_grid: bool, fill_fields: bool| {
        let seen = Cell::new((Rect::NOTHING, Rect::NOTHING));
        let _ = in_room(room, |ui| {
            let grid = Grid::new(PAIR);
            let grid = if fill_grid { grid.fill_width() } else { grid };
            grid.show(ui, |ui, _| {
                let field = |ui: &mut Ui, name: &'static str| {
                    let field = NumberField::new(name, Bind::given(Some(10.0)));
                    let field = if fill_fields { field.sizing(Sizing::FillWidth) } else { field };
                    field.show(ui).response.rect
                };
                seen.set((field(ui, "Width"), field(ui, "Height")));
            });
        });
        seen.get()
    };
    for (fill_grid, fill_fields) in [(false, false), (false, true), (true, false), (true, true)] {
        let what = format!("grid fills {fill_grid}, fields fill {fill_fields}");
        // The two leasts alone fill this room but for a point, less than the gap between the columns.
        let room = 2.0 * LEAST + 1.0;
        let (first, second) = fields(room, fill_grid, fill_fields);
        assert!(second.top() >= first.bottom() - SNAP, "{what}: the second field goes under the first: {first:?} {second:?}");
        assert!(first.right() <= room + SNAP && second.right() <= room + SNAP, "{what}: no field runs past the room: {first:?} {second:?}");
        let room = 2.5 * LEAST;
        let (first, second) = fields(room, fill_grid, fill_fields);
        assert!(second.top() < first.bottom() && second.left() >= first.right() - SNAP, "{what}: they share a line: {first:?} {second:?}");
        assert!(second.right() <= room + SNAP, "{what}: both fit the wider room: {second:?}");
    }
}

/// What the first of two grid cells holds in `containers_in_cells`.
#[derive(Clone, Copy, Debug)]
enum Holds {
    /// A row with a least width, which fills its column when the flag is set.
    Least(bool),
    /// A stack around a child of a fixed width, which fills its column when the flag is set.
    Child(bool),
    /// A stack that fills its column and scrolls a wider child along x.
    Scrolled,
    /// A row that fills its column, scrolls along x and has a least width.
    ScrolledLeast,
    /// A stack around a stack around a child of a fixed width; both stacks fill the width they are in.
    Nested,
    /// A row that fills its column with two children of half the width: one of a fixed width, and one in a stack that
    /// takes the rest of the row.
    InRow,
    /// A stack around a memoized stack around a child of a fixed width; both stacks fill the width they are in.
    NestedMemo,
    /// `Nested` with an outer stack that scrolls along x.
    NestedScrolled,
}

/// A stack that fills its width around a child `width` wide.
fn filling_stack(width: &mut f32, ui: &mut Ui) {
    Stack::new().fill_width().id_salt("inner").show(ui, |ui, _| {
        Block::new(Vec2::new(*width, 20.0)).show(ui);
    });
}

/// The width the first cell's content asks for in `containers_in_cells`.
const ASKS: f32 = 200.0;

/// The rects of the two containers in a grid over `columns` that fills a room `width` wide: `holds` in the first, a
/// stack around a narrow child in the second.
fn containers_in_cells(columns: &'static [ColumnWidth], width: f32, holds: Holds, direction: Direction) -> (Rect, Rect, Frames) {
    let seen = Cell::new((Rect::NOTHING, Rect::NOTHING));
    let frames = in_room(width, |ui| {
        with_env(
            ui,
            |o| o.direction = Some(direction),
            |ui| {
                Grid::new(columns).fill_width().show(ui, |ui, _| {
                    let block = |ui: &mut Ui, width: f32| {
                        Block::new(Vec2::new(width, 20.0)).show(ui);
                    };
                    let (mut asks, mut half) = (ASKS, ASKS / 2.0);
                    let row = Row::new().id_salt("first").least_points(ASKS);
                    let stack = Stack::new().id_salt("first");
                    let first = match holds {
                        Holds::Least(true) => row.fill_width().show(ui, |ui, _| block(ui, 20.0)).output.rect,
                        Holds::ScrolledLeast => row.fill_width().scroll(Scroll::horizontal()).show(ui, |ui, _| block(ui, 20.0)).output.rect,
                        Holds::Least(false) => row.show(ui, |ui, _| block(ui, 20.0)).output.rect,
                        Holds::Child(true) => stack.fill_width().show(ui, |ui, _| block(ui, ASKS)).output.rect,
                        Holds::Child(false) => stack.show(ui, |ui, _| block(ui, ASKS)).output.rect,
                        Holds::Scrolled => stack.fill_width().scroll(Scroll::horizontal()).show(ui, |ui, _| block(ui, ASKS)).output.rect,
                        Holds::Nested => stack.fill_width().show(ui, |ui, _| filling_stack(&mut asks, ui)).output.rect,
                        Holds::NestedScrolled => {
                            let scrolled = stack.fill_width().scroll(Scroll::horizontal());
                            scrolled.show(ui, |ui, _| filling_stack(&mut asks, ui)).output.rect
                        }
                        Holds::NestedMemo => {
                            let around = stack.fill_width().show(ui, |ui, _| {
                                MemoView::new("inner view", ASKS, filling_stack).show(ui);
                            });
                            around.output.rect
                        }
                        Holds::InRow => {
                            let row = Row::new().id_salt("first").fill_width().show(ui, |ui, _| {
                                block(ui, ASKS / 2.0);
                                filling_stack(&mut half, ui);
                            });
                            row.output.rect
                        }
                    };
                    let second = Stack::new().fill_width().id_salt("second").show(ui, |ui, _| block(ui, 20.0)).output.rect;
                    seen.set((first, second));
                });
            },
        );
    });
    let (first, second) = seen.get();
    (first, second, frames)
}

/// A container is cut to its column's room, and what its content asks for past that room counts when the grid decides
/// whether its columns fit: they stack where the leasts do not fit, and where they do the wide column takes its least
/// from the other one. Regression: the grid counted the cut width, kept both columns and squeezed the containers.
#[trial]
fn containers_wider_than_their_columns_make_the_grid_ask_for_their_least() {
    const FILLS: &[ColumnWidth] = &[ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
    for direction in [Direction::Ltr, Direction::Rtl] {
        for holds in [
            Holds::Least(true),
            Holds::Least(false),
            Holds::ScrolledLeast,
            Holds::Child(true),
            Holds::Child(false),
            Holds::Nested,
            Holds::InRow,
            Holds::NestedMemo,
        ] {
            let what = format!("{holds:?}, {direction:?}");
            let (first, second, _) = containers_in_cells(FILLS, ASKS + 10.0, holds, direction);
            assert!(second.top() >= first.bottom() - SNAP, "{what}: the second goes under the first: {first:?} {second:?}");
            assert!(first.width() >= ASKS - SNAP, "{what}: the first has the width it asks for: {first:?}");
            let (first, second, _) = containers_in_cells(FILLS, 1.5 * ASKS, holds, direction);
            assert!(second.top() < first.bottom(), "{what}: both leasts fit on one row: {first:?} {second:?}");
            assert!(first.width() >= ASKS - SNAP, "{what}: the first column keeps its least: {first:?}");
            assert!(!first.shrink(SNAP).intersects(second), "{what}: the columns stand beside each other: {first:?} {second:?}");
        }
    }
}

/// A container in a content column that needs more than a fixed column leaves it stacks the grid. Regression: the grid
/// counted the width the container was cut to, which always fits beside the fixed column, and no width at all for one
/// that fills the column.
#[trial]
fn a_container_wider_than_a_fixed_column_leaves_it_stacks_the_grid() {
    const BESIDE_FIXED: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::Fixed(60.0)];
    for direction in [Direction::Ltr, Direction::Rtl] {
        for holds in [Holds::Least(false), Holds::Child(false), Holds::Least(true), Holds::Child(true), Holds::Nested] {
            let what = format!("{holds:?}, {direction:?}");
            let (first, second, _) = containers_in_cells(BESIDE_FIXED, ASKS + 10.0, holds, direction);
            assert!(second.top() >= first.bottom() - SNAP, "{what}: the second goes under the first: {first:?} {second:?}");
            assert!(first.width() >= ASKS - SNAP, "{what}: the first has the width it asks for: {first:?}");
        }
    }
}

/// A content column whose cells all fill it is as wide as the widest content of theirs, so the next column starts after
/// it. With a cell that does not fill it the column keeps that cell's width. Regression: a column with filling cells
/// alone measured no width, and the next column covered it.
#[trial]
fn a_content_column_of_filling_cells_takes_the_width_of_their_content() {
    const BESIDE_FIXED: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::Fixed(60.0)];
    for direction in [Direction::Ltr, Direction::Rtl] {
        for holds in [Holds::Least(true), Holds::Child(true), Holds::Nested] {
            let what = format!("{holds:?}, {direction:?}");
            let (first, second, _) = containers_in_cells(BESIDE_FIXED, 2.0 * ASKS, holds, direction);
            assert!(second.top() < first.bottom(), "{what}: they share a row: {first:?} {second:?}");
            // A stack in a stack takes the width it is offered, so the outer one's content is as wide as the room.
            if !matches!(holds, Holds::Nested) {
                assert!((first.width() - ASKS).abs() <= SNAP, "{what}: the first is as wide as its content: {first:?}");
            }
            let after = if direction == Direction::Rtl { first.left() - second.right() } else { second.left() - first.right() };
            assert!(after >= -SNAP, "{what}: the second stands after the first: {first:?} {second:?}");
        }
    }

    let seen = Cell::new((Rect::NOTHING, Rect::NOTHING));
    let _ = in_room(2.0 * ASKS, |ui| {
        Grid::new(BESIDE_FIXED).show(ui, |ui, _| {
            let filling = Stack::new().fill_width().show(ui, |ui, _| {
                Block::new(Vec2::new(ASKS / 2.0, 20.0)).show(ui);
            });
            Block::new(Vec2::new(20.0, 20.0)).show(ui);
            let own = Block::new(Vec2::new(ASKS, 20.0)).show(ui).rect;
            seen.set((filling.output.rect, own));
        });
    });
    let (filling, own) = seen.get();
    assert!((filling.width() - own.width()).abs() <= SNAP, "the filling cell shows across the column: {filling:?} {own:?}");
}

/// A grid with a memoized container stacks its cells like the same grid with direct content, including on replay.
#[trial]
fn a_memoized_container_reports_the_same_width_as_a_direct_container() {
    const FILLS: &[ColumnWidth] = &[ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];

    fn wide_stack(_: &mut (), ui: &mut Ui) -> Rect {
        Stack::new()
            .fill_width()
            .show(ui, |ui, _| {
                Block::new(Vec2::new(ASKS, 20.0)).show(ui);
            })
            .output
            .rect
    }

    let sample = |frames: &mut Frames, memo, direction| {
        let mut seen = (Rect::NOTHING, Rect::NOTHING);
        frames.frame(vec![], |ui| {
            let room = Rect::from_min_size(ui.available_rect_before_wrap().min, Vec2::new(ASKS + 10.0, 600.0));
            Stack::new().fill().show_at(ui, room, |ui, _| {
                with_env(
                    ui,
                    |o| o.direction = Some(direction),
                    |ui| {
                        Grid::new(FILLS).fill_width().show(ui, |ui, _| {
                            seen.0 = if memo {
                                MemoView::new("wide stack", (), wide_stack).show(ui).expect("the cell is visible")
                            } else {
                                wide_stack(&mut (), ui)
                            };
                            seen.1 = Block::new(Vec2::new(20.0, 20.0)).show(ui).rect;
                        });
                    },
                );
            });
        });
        seen
    };

    for direction in [Direction::Ltr, Direction::Rtl] {
        let (mut direct, mut memo) = (Frames::new(), Frames::new());
        let mut replayed = false;
        for frame in 0..4 {
            let what = format!("{direction:?}, frame {frame}");
            let (first, second) = sample(&mut direct, false, direction);
            let (memo_first, memo_second) = sample(&mut memo, true, direction);
            assert!(second.top() >= first.bottom() - SNAP, "{what}: the direct grid stacks");
            assert!(memo_second.top() >= memo_first.bottom() - SNAP, "{what}: the memoized grid stacks");
            assert!((memo_first.width() - first.width()).abs() <= SNAP, "{what}: both containers take the same width");
            assert!((memo_second.top() - second.top()).abs() <= SNAP, "{what}: both grids place the second cell at the same height");
            if frame > 0 {
                replayed |= last_pass_memo_runs(&memo.ctx).iter().any(|run| run.2 == MemoRun::Replayed);
            }
        }
        assert!(replayed, "{direction:?}: the memoized container replays on an idle frame");
    }
}

/// A memoized container that fills a content column leaves the column's width to the cells that do not fill it, and is
/// as wide as its content where every cell fills it, as the container shown directly does, also on replay and in a
/// memoized view of its own. Regression: the view took the room before the next column as an ordinary cell, so the
/// column was as wide as that room.
#[trial]
fn a_memoized_filling_container_shares_a_content_column_like_a_direct_one() {
    const BESIDE_FIXED: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::Fixed(60.0)];
    /// More than the gap between two columns.
    const MOST_GAP: f32 = 40.0;

    fn filling(width: &mut f32, ui: &mut Ui) -> Rect {
        let stack = Stack::new().fill_width().show(ui, |ui, _| {
            Block::new(Vec2::new(*width, 20.0)).show(ui);
        });
        stack.output.rect
    }
    fn nested(width: &mut f32, ui: &mut Ui) -> Rect {
        MemoView::new("inner view", *width, filling).show(ui).expect("the cell is visible")
    }

    #[derive(Clone, Copy, Debug)]
    enum Shown {
        Direct,
        Memo,
        Nested,
    }
    // The rects of the filling cell, of the cell beside it and of the ordinary cell below it, if there is one.
    let sample = |frames: &mut Frames, how, (width, ordinary): (f32, Option<f32>), direction| {
        let mut seen = [Rect::NOTHING; 3];
        frames.frame(vec![], |ui| {
            let room = Rect::from_min_size(ui.available_rect_before_wrap().min, Vec2::new(2.0 * ASKS, 600.0));
            Stack::new().fill().show_at(ui, room, |ui, _| {
                with_env(
                    ui,
                    |o| o.direction = Some(direction),
                    |ui| {
                        Grid::new(BESIDE_FIXED).show(ui, |ui, _| {
                            seen[0] = match how {
                                Shown::Direct => filling(&mut { width }, ui),
                                Shown::Memo => MemoView::new("filling", width, filling).show(ui).expect("the cell is visible"),
                                Shown::Nested => MemoView::new("outer view", width, nested).show(ui).expect("the cell is visible"),
                            };
                            seen[1] = Block::new(Vec2::new(20.0, 20.0)).show(ui).rect;
                            if let Some(ordinary) = ordinary {
                                seen[2] = Block::new(Vec2::new(ordinary, 20.0)).show(ui).rect;
                            }
                        });
                    },
                );
            });
        });
        seen
    };

    let (half, whole) = (ASKS / 2.0, ASKS);
    for direction in [Direction::Ltr, Direction::Rtl] {
        for how in [Shown::Memo, Shown::Nested] {
            for (cells, column) in [((half, Some(whole)), whole), ((half, None), half), ((whole, Some(half)), half)] {
                let (mut direct, mut memo) = (Frames::new(), Frames::new());
                let mut replayed = false;
                for frame in 0..4 {
                    let what = format!("{direction:?}, {how:?}, {cells:?}, frame {frame}");
                    let expected = sample(&mut direct, Shown::Direct, cells, direction);
                    let seen = sample(&mut memo, how, cells, direction);
                    for (memoized, shown) in seen.iter().zip(&expected) {
                        let apart = (memoized.min - shown.min).length().max((memoized.max - shown.max).length());
                        assert!(memoized == shown || apart <= SNAP, "{what}: {seen:?} against the direct {expected:?}");
                    }
                    let beside = if direction == Direction::Rtl { seen[0].right() - seen[1].right() } else { seen[1].left() - seen[0].left() };
                    assert!((column - SNAP..column + MOST_GAP).contains(&beside), "{what}: the next column starts after {column}: {beside}");
                    if frame > 0 {
                        replayed |= last_pass_memo_runs(&memo.ctx).iter().any(|run| run.2 == MemoRun::Replayed);
                    }
                }
                assert!(replayed, "{direction:?}, {how:?}, {cells:?}: the container replays on an idle frame");
            }
        }
    }
}

/// A memoized view with a filling container and an ordinary egui allocation wider than it is an ordinary cell: the next
/// column starts after the allocation, also on replay. One narrower than the container's content leaves the view a cell
/// that fills its column.
#[trial]
fn a_memoized_view_with_a_wider_plain_allocation_is_an_ordinary_cell() {
    const BESIDE_FIXED: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::Fixed(60.0)];
    /// More than the gap between two columns.
    const MOST_GAP: f32 = 40.0;
    const FILLS: f32 = ASKS / 4.0;

    fn mixed(plain: &mut f32, ui: &mut Ui) -> f32 {
        let stack = Stack::new().fill_width().show(ui, |ui, _| {
            Block::new(Vec2::new(FILLS, 20.0)).show(ui);
        });
        ui.allocate_space(Vec2::new(*plain, 10.0));
        stack.output.rect.left()
    }

    for (plain, column) in [(ASKS, ASKS), (FILLS / 2.0, FILLS)] {
        let mut frames = Frames::new();
        let mut runs = Vec::new();
        for frame in 0..4 {
            let (mut left, mut beside) = (0.0, 0.0);
            frames.frame(vec![], |ui| {
                let room = Rect::from_min_size(ui.available_rect_before_wrap().min, Vec2::new(2.0 * ASKS, 600.0));
                Stack::new().fill().show_at(ui, room, |ui, _| {
                    Grid::new(BESIDE_FIXED).show(ui, |ui, _| {
                        left = MemoView::new("mixed", plain, mixed).show(ui).expect("the cell is visible");
                        beside = Block::new(Vec2::new(20.0, 20.0)).show(ui).rect.left();
                    });
                });
            });
            let start = beside - left;
            assert!((column - SNAP..column + MOST_GAP).contains(&start), "{plain} wide, frame {frame}: the next column starts at {start}");
            runs.extend(last_pass_memo_runs(&frames.ctx).iter().map(|run| run.2));
        }
        assert!(runs.contains(&MemoRun::Replayed), "{plain} wide: the view replays on an idle frame: {runs:?}");
    }
}

/// What a body scrolls along x past its column does not make the grid ask its columns for their least.
#[trial]
fn a_body_that_scrolls_along_x_fits_its_column() {
    const FILLS: &[ColumnWidth] = &[ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
    for holds in [Holds::Scrolled, Holds::NestedScrolled] {
        let (first, second, frames) = containers_in_cells(FILLS, 1.5 * ASKS, holds, Direction::Ltr);
        assert!(second.top() < first.bottom(), "{holds:?}: they share a row: {first:?} {second:?}");
        assert!((first.width() - second.width()).abs() <= SNAP, "{holds:?}: each column keeps its share: {first:?} {second:?}");
        assert!(shrink_least_runs(&frames.ctx).is_empty(), "{holds:?}: the grid measures once");
    }
}

/// A table that takes its width from its columns counts them whole when the grid around it asks what its cells need, so
/// it goes under the first cell where the two do not fit. Regression: a probe read no width for the columns that take
/// their width from their cells.
#[trial]
fn a_table_sized_by_its_columns_counts_them_in_a_grid() {
    const NAMES: [&str; 2] = ["Incomprehensibilities", "Counterrevolutionaries"];
    let widths = [ColumnWidth::Content, ColumnWidth::Even, ColumnWidth::fill(1.0)];
    for (width, empty) in widths.into_iter().flat_map(|width| [(width, false), (width, true)]) {
        let seen = Cell::new((Rect::NOTHING, Rect::NOTHING));
        let table = |ui: &mut Ui| {
            let header = |at: usize| if empty { NAMES[at] } else { "" };
            let columns = vec![ColumnSpec::new(ColumnKey::new("a"), header(0), width), ColumnSpec::new(ColumnKey::new("b"), header(1), width)];
            let keys: &[usize] = if empty { &[] } else { &[0, 1] };
            let source = keyed(keys, |key: &usize| *key);
            let shown = Table::new("Terms", columns)
                .sizing(Sizing::Content)
                .header(empty)
                .show_items(ui, &source, &mut |key, icx| ListRow::new(NAMES[*key]).cells(icx.cells()).cell(ColumnKey::new("b"), NAMES[1 - *key]));
            shown.response.rect
        };
        let _ = in_room(1000.0, |ui| seen.set((table(ui), Rect::NOTHING)));
        let natural = seen.get().0.width();
        let word = word_width();
        assert!(natural > word, "{width:?}, empty {empty}: the table takes its column widths");
        let _ = in_room(natural + word / 2.0, |ui| {
            Grid::new(HALVES).show(ui, |ui, _| {
                let first = Text::new(WORD).show(ui).rect;
                seen.set((table(ui), first));
            });
        });
        let (shown, first) = seen.get();
        assert!(shown.top() >= first.bottom() - SNAP, "{width:?}, empty {empty}: the table goes under the word: {first:?} {shown:?}");
        assert!(shown.width() >= natural - SNAP, "{width:?}, empty {empty}: the table keeps its columns: {natural} {shown:?}");
    }
}

/// A list and a row of a field with its buttons that fill a column narrow with it: the grid keeps its label column
/// beside them while their least fits the room.
#[trial]
fn a_list_and_a_field_with_buttons_narrow_in_a_grid() {
    let choices = [Entry::new(0_u8, "Use the profile that is embedded in the document when there is one"), Entry::new(1, "None")];
    let seen = Cell::new([Rect::NOTHING; 5]);
    let room = 340.0;
    let _ = in_room(room, |ui| {
        Grid::new(SIDE_AND_MAIN).fill_width().show(ui, |ui, _| {
            let profile = Text::new("Profile").show(ui).rect;
            let list = Select::new("Profile", Bind::given(0_u8), &choices).sizing(Sizing::FillWidth).show(ui).response.rect;
            let folder = Text::new("Folder").show(ui).rect;
            let mut path = "/a/folder/with/a/long/name/that/the/field/does/not/show/whole".to_owned();
            let row = Row::new().fill_width().show(ui, |ui, _| {
                let field = TextField::new("Folder", Bind::bound(&mut path)).sizing(Sizing::FillWidth).show(ui).response.rect;
                Button::new("Browse").show(ui);
                Button::new("Reset").show(ui);
                field
            });
            seen.set([profile, list, folder, row.output.rect, row.inner.unwrap_or(Rect::NOTHING)]);
        });
    });
    let [profile, list, folder, row, field] = seen.get();
    for (what, label, control) in [("the list", profile, list), ("the row", folder, row)] {
        assert!(control.top() < label.bottom() && control.left() >= label.right() - SNAP, "{what} stands beside its label: {label:?} {control:?}");
        assert!(control.right() <= room + SNAP, "{what} ends inside the room: {control:?}");
    }
    assert!(field.width() > 0.0 && field.right() <= row.right(), "the field keeps a width in its row: {field:?} {row:?}");
}

#[trial]
fn an_overflowing_container_above_the_size_limit_starts_no_least_probe() {
    const FILLS: &[ColumnWidth] = &[ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
    const HEIGHT: f32 = 33_000.0;
    let frames = in_room(ASKS + 10.0, |ui| {
        Grid::new(FILLS).fill_width().show(ui, |ui, _| {
            Stack::new().fill_width().show(ui, |ui, _| {
                // Each child fits the size guard on its own.
                Block::new(Vec2::new(ASKS, HEIGHT / 2.0)).show(ui);
                Block::new(Vec2::new(20.0, HEIGHT / 2.0)).show(ui);
            });
            Block::new(Vec2::new(20.0, 20.0)).show(ui);
        });
    });
    assert!(shrink_least_runs(&frames.ctx).is_empty(), "the oversized container starts no least probe");
}

#[trial]
fn an_overflowing_container_shown_at_a_rect_leaves_the_grid_cells_on_one_row() {
    const FILLS: &[ColumnWidth] = &[ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
    let cell = Vec2::new(20.0, 20.0);
    let seen = Cell::new((Rect::NOTHING, Rect::NOTHING));
    let frames = in_room(ASKS + 10.0, |ui| {
        Grid::new(FILLS).fill_width().show(ui, |ui, _| {
            let first = Block::new(cell).show(ui).rect;
            let rect = Rect::from_min_size(first.left_bottom(), cell);
            Stack::new().fill_width().show_at(ui, rect, |ui, _| {
                Block::new(Vec2::new(ASKS, cell.y)).show(ui);
            });
            let second = Block::new(cell).show(ui).rect;
            seen.set((first, second));
        });
    });
    let (first, second) = seen.get();
    assert!((second.top() - first.top()).abs() <= SNAP && second.left() >= first.right() - SNAP, "the cells share one row: {first:?} {second:?}");
    assert!(shrink_least_runs(&frames.ctx).is_empty(), "the placed container starts no least probe");
}

/// A content-sized grid reserves its last column's declared width, a least or a fixed width, past a content column that
/// a later row widened, in both directions. Regression: it reserved what the last column's cell took, so that column
/// ran past the grid.
#[trial]
fn a_content_sized_grid_is_as_wide_as_its_last_columns_declared_width() {
    const WIDTH: f32 = 170.0;
    const LEAST: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::fill_at_least(1.0, WIDTH)];
    const FIXED: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::Fixed(WIDTH)];
    for columns in [LEAST, FIXED] {
        for direction in [Direction::Ltr, Direction::Rtl] {
            let seen = Cell::new((Rect::NOTHING, Rect::NOTHING));
            let _ = in_room(800.0, |ui| {
                with_env(
                    ui,
                    |o| o.direction = Some(direction),
                    |ui| {
                        let mut field = Rect::NOTHING;
                        let grid = Grid::new(columns).show(ui, |ui, _| {
                            Text::new("X").show(ui);
                            // It stands at its column's start edge.
                            field = NumberField::new("X", Bind::given(Some(10.0))).show(ui).response.rect;
                            Text::new(WORD).show(ui);
                        });
                        seen.set((field, grid.output.rect));
                    },
                );
            });
            let (field, grid) = seen.get();
            let room = if direction == Direction::Rtl { field.right() - grid.left() } else { grid.right() - field.left() };
            assert!(grid.expand(SNAP).contains_rect(field), "{columns:?}, {direction:?}: the field is inside the grid: {field:?} {grid:?}");
            assert!(room >= WIDTH - SNAP, "{columns:?}, {direction:?}: the last column ends inside the grid: {field:?} {grid:?}");
        }
    }
}

#[trial]
fn a_picture_takes_the_width_it_is_given() {
    let width = |room: f32| {
        let seen = Cell::new(0.0);
        let _ = in_room(room, |ui| {
            let mut point = [Mixed::Same(0.5), Mixed::Same(0.5)];
            seen.set(PointPicker::new(Bind::bound(&mut point), 0.0..=1.0, 0.0..=1.0).show(ui).response.rect.width());
        });
        seen.get()
    };
    let (wide, wider) = (width(500.0), width(700.0));
    assert!((wide - 500.0).abs() <= SNAP && (wider - 700.0).abs() <= SNAP, "the picture follows its room");
}

/// Check boxes with their labels after them stand two to a line in a grid of two content columns, as a dialog's
/// Effects box (Bold beside Italic, Underline beside Strikethrough): each cell is as wide as its box and label, not
/// the whole grid, so the columns fit beside each other.
#[trial]
fn labelled_check_boxes_stand_two_to_a_line() {
    let seen = Cell::new([Rect::NOTHING; 4]);
    let _ = in_room(400.0, |ui| {
        Grid::new(HALVES).show(ui, |ui, _| {
            let mut rects = [Rect::NOTHING; 4];
            for (at, label) in ["Bold", "Italic", "Underline", "Strikethrough"].into_iter().enumerate() {
                rects[at] = Checkbox::new(Bind::given(false)).label(label).id_salt(label).show(ui).response.rect;
            }
            seen.set(rects);
        });
    });
    let [bold, italic, underline, strike] = seen.get();
    let beside = |a: Rect, b: Rect| (a.center().y - b.center().y).abs() <= SNAP && a.right() <= b.left() + SNAP;
    assert!(beside(bold, italic), "Italic stands beside Bold: {bold:?} {italic:?}");
    assert!(beside(underline, strike), "Strikethrough stands beside Underline: {underline:?} {strike:?}");
    assert!(underline.top() >= bold.bottom() - SNAP, "the second pair is on the next line");
    assert!((italic.left() - strike.left()).abs() <= SNAP, "the second column starts at one edge");
}

/// The room and the rect of a button that fills its width under a content-sized grid of `columns` holding `cells`.
fn button_after(columns: &'static [ColumnWidth], width: f32, direction: Direction, cells: impl Fn(&mut Ui)) -> (Rect, Rect) {
    let seen = Cell::new((Rect::NOTHING, Rect::NOTHING));
    let mut frames = Frames::new();
    frames.idle(4, |ui| {
        let room = Rect::from_min_size(ui.available_rect_before_wrap().min, Vec2::new(width, 600.0));
        with_env(
            ui,
            |o| o.direction = Some(direction),
            |ui| {
                Stack::new().fill().show_at(ui, room, |ui, _| {
                    Grid::new(columns).show(ui, |ui, _| cells(ui));
                    seen.set((room, Button::new("Apply").sizing(Sizing::FillWidth).show(ui).rect));
                });
            },
        );
    });
    seen.get()
}

/// A content-sized grid with a fill column measures no wider than its room, so what fills its width after the grid ends
/// at the room, in both directions. The grid holds label and field pairs that fit beside each other, or a wrapping
/// label that asks the columns for their least. Regression: the button ran past the room by the label columns' widths.
#[trial]
fn what_follows_a_content_sized_grid_with_a_fill_column_keeps_to_the_room() {
    const PAIRS: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::fill(1.0), ColumnWidth::Content, ColumnWidth::fill(1.0)];
    let fields = |ui: &mut Ui| {
        for label in ["X", "Y", "In", "Angle"] {
            Text::new(label).show(ui);
            NumberField::new(label, Bind::given(Some(10.0))).show(ui);
        }
    };
    let wrapping = |ui: &mut Ui| {
        Text::new(LONG).show(ui);
        Text::new(WORD).show(ui);
    };
    for direction in [Direction::Ltr, Direction::Rtl] {
        for width in [260.0, 500.0] {
            for (what, (room, button)) in [
                ("fields", button_after(PAIRS, width, direction, fields)),
                ("wrapping label", button_after(SIDE_AND_MAIN, width, direction, wrapping)),
            ] {
                let ends = (button.left() - room.left()).abs() <= SNAP && (button.right() - room.right()).abs() <= SNAP;
                assert!(ends, "{what} in {width}, {direction:?}: the button spans the room {room:?}: {button:?}");
            }
        }
    }
}

/// A block in a content-sized grid that is wider than the room keeps its whole extent, so what fills its width after the
/// grid ends where the block ends, in both directions. The block runs past the cell of a column that gives way, or takes
/// no cell and ends past the cells or between the room's end and where the first sweep ends them. Regression: the grid
/// measured narrower than the block by what its content column took off the fill column.
#[trial]
fn what_runs_past_the_cells_of_a_content_sized_grid_counts_whole() {
    const GIVING: &[ColumnWidth] = &[ColumnWidth::fill(1.0).giving_way(), ColumnWidth::Content];
    const ROOM: f32 = 500.0;
    const IN_CELL: f32 = 600.0;
    const OUTSIDE: f32 = 750.0;
    // Past the room by less than `WORD` is wide, which is how far past it the first sweep places the field's end.
    const WITHIN: f32 = 510.0;
    let in_cell = |ui: &mut Ui| {
        Stack::new().show(ui, |ui, _| {
            ui.allocate_space(Vec2::new(IN_CELL, 10.0));
        });
        Text::new(LONG).show(ui);
    };
    let outside = |ui: &mut Ui, wide: f32| {
        Text::new(WORD).show(ui);
        NumberField::new(WORD, Bind::given(Some(10.0))).show(ui);
        ui.allocate_space(Vec2::new(wide, 10.0));
    };
    for direction in [Direction::Ltr, Direction::Rtl] {
        for (what, wide, (room, button)) in [
            ("in a cell", IN_CELL, button_after(GIVING, ROOM, direction, in_cell)),
            ("outside the cells", OUTSIDE, button_after(SIDE_AND_MAIN, ROOM, direction, |ui| outside(ui, OUTSIDE))),
            ("outside, short of the swept cells", WITHIN, button_after(SIDE_AND_MAIN, ROOM, direction, |ui| outside(ui, WITHIN))),
        ] {
            assert!((button.width() - wide).abs() <= SNAP, "{what}, {direction:?}: the button is as wide as the block: {button:?}");
            let start = if direction == Direction::Rtl { button.right() - room.right() } else { button.left() - room.left() };
            assert!(start.abs() <= SNAP, "{what}, {direction:?}: the button starts at the start of the room {room:?}: {button:?}");
        }
    }
}

/// A fill-width grid over `columns` of two long texts and a word, with a row of words under it, in an egui scroll area of
/// a popover sized from it, or straight in a room when it is `given` its width. Returns where the texts of the three cells of the first row
/// and of the second are painted, and the popover's rect.
fn wrapped_rows(columns: &'static [ColumnWidth], given: bool, direction: Direction) -> ([Rect; 3], [Rect; 3], Option<Rect>) {
    const MOST: f32 = 420.0;
    const FIRST: [&str; 3] = [LONG, OTHER, "Copies"];
    const SECOND: [&str; 3] = ["Name", "Paper", "Tray"];
    let mut fixture = Fixture::new(move |ui| {
        let grid = |ui: &mut Ui| {
            Grid::new(columns).fill_width().show(ui, |ui, _| {
                for text in FIRST.into_iter().chain(SECOND) {
                    Text::new(text).show(ui);
                }
            });
        };
        with_env(
            ui,
            |o| o.direction = Some(direction),
            |ui| match given {
                true => {
                    let room = Rect::from_min_size(ui.available_rect_before_wrap().min, Vec2::new(MOST, 600.0));
                    Stack::new().fill().show_at(ui, room, |ui, _| grid(ui));
                }
                false => {
                    Popover::new("Print", Bind::given(true)).at_point(egui::pos2(10.0, 10.0)).show(ui, |ui, _| {
                        egui::ScrollArea::vertical().id_salt("jobs").max_height(500.0).show(ui, grid);
                    });
                }
            },
        );
    });
    fixture.room(Vec2::new(MOST + 20.0, 800.0)).record_paint();
    fixture.settle();
    let popover = fixture.by_role(craft_ui::contract::Role::DIALOG).first().map(|target| target.rect);
    let texts = fixture.texts();
    let painted = |text: &str| texts.iter().find(|run| run.text == text).map(|run| run.rect).expect("the text is painted");
    (FIRST.map(painted), SECOND.map(painted), popover)
}

/// A row is as tall as its texts are at the widths its columns show at, in a body sized from its content and in one
/// given its width: no text runs into the row under it or out of the popover. Regression: the row kept the height its
/// texts had at the wider widths the columns measured at, and their last lines were cut.
#[trial]
fn a_row_holds_every_line_of_a_text_a_fill_column_wraps() {
    const FILL: ColumnWidth = ColumnWidth::fill(1.0);
    const PLAIN: &[ColumnWidth] = &[FILL, FILL, ColumnWidth::Content];
    const GIVING: &[ColumnWidth] = &[FILL.giving_way(), FILL.giving_way(), ColumnWidth::Content];
    const CONTENT_FIRST: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::fill_at_least(1.0, 90.0), ColumnWidth::Content];
    for direction in [Direction::Ltr, Direction::Rtl] {
        for (what, columns, given) in [
            ("fill columns in a popover", PLAIN, false),
            ("columns that give way in a popover", GIVING, false),
            ("a wrapping content column beside a fill column", CONTENT_FIRST, true),
        ] {
            let (first, second, popover) = wrapped_rows(columns, given, direction);
            assert!(first[1].height() > first[2].height() * 1.5, "{what}, {direction:?}: the second text wraps: {first:?}");
            for text in first {
                for under in second {
                    assert!(text.bottom() <= under.top() + SNAP, "{what}, {direction:?}: {text:?} ends above the next row's {under:?}");
                }
            }
            assert_eq!(popover.is_none(), given, "{what}: only the content-sized body is a popover");
            if let Some(popover) = popover {
                assert!(second.iter().all(|text| popover.contains_rect(*text)), "{what}, {direction:?}: {popover:?} holds the last row {second:?}");
            }
        }
    }
}

/// A combo box narrows below its widest option, as a text field narrows below its text: in a grid of two fill columns
/// too narrow for that option, the combo box and the field beside it share the line and stay inside the room.
#[trial]
fn a_combo_box_narrows_below_its_widest_option_in_a_grid() {
    const ROOM: f32 = 160.0;
    const PAIR: &[ColumnWidth] = &[ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
    let options = [Entry::new(LONG.to_owned(), LONG)];
    let seen = Cell::new((Rect::NOTHING, Rect::NOTHING));
    let _ = in_room(ROOM, |ui| {
        Grid::new(PAIR).show(ui, |ui, _| {
            let combo = ComboBox::new("Size", Bind::given("1x".to_owned()), &options).show(ui).edit.response.rect;
            let field = TextField::new("Suffix", Bind::given(String::new())).show(ui).response.rect;
            seen.set((combo, field));
        });
    });
    let (combo, field) = seen.get();
    assert!((combo.center().y - field.center().y).abs() <= SNAP, "the field stands beside the combo box: {combo:?} {field:?}");
    assert!(combo.right() <= field.left() + SNAP, "the combo box ends before the field: {combo:?} {field:?}");
    assert!(field.right() <= ROOM + SNAP, "both fit the room: {field:?}");
}
