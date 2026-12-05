//! A memoized view in a `Grid` cell or a `Row` lands where the same content shown directly there does.

use craft_behavior::ColumnWidth;
use craft_ui::contract::{MemoView, Scroll, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout::{CellAlign, RowAlign};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::runtime::env::{Direction, with_env};
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::{Frames, pointer, trial};
use egui::{Pos2, Rect, Ui, Vec2};

static HALVES: [ColumnWidth; 2] = [ColumnWidth::fill(0.5), ColumnWidth::fill(0.5)];
static CONTENT_FIRST: [ColumnWidth; 2] = [ColumnWidth::Content, ColumnWidth::fill(1.0)];

/// Half a pixel at the scales the box runs.
const SLACK: f32 = 0.5;

/// A line of text, shown directly or as a memoized view's content.
fn line(_: &mut (), ui: &mut Ui) -> Rect {
    Text::new("A").show(ui).rect
}

/// A stack of four lines, shown directly or as a memoized view's content.
fn four_lines(_: &mut (), ui: &mut Ui) {
    Stack::new().show(ui, |ui, _| {
        for text in ["One", "Two", "Three", "Four"] {
            let _ = Text::new(text).show(ui);
        }
    });
}

/// The bodies a line is shown in, beside a stack of four lines.
#[derive(Clone, Copy, Debug)]
enum Around {
    /// The first cell of a grid of two equal columns whose cells sit as the `CellAlign` says.
    Halves(CellAlign),
    /// The first cell of a grid whose first column takes its content's width.
    ContentColumn,
    /// A `Row` that spreads its children over its room.
    SpreadRow,
}

/// Where a line of text lands in `around`, beside a stack of four lines, in `direction`, in the last of four frames:
/// shown directly or, with `memo`, in a `MemoView`.
fn line_beside_a_stack(around: Around, direction: Direction, memo: bool) -> Rect {
    let mut frames = Frames::new();
    let mut seen = Rect::NOTHING;
    let cells = |ui: &mut Ui| {
        let seen = if memo { MemoView::new("line", (), line).show(ui).unwrap_or(Rect::NOTHING) } else { line(&mut (), ui) };
        four_lines(&mut (), ui);
        seen
    };
    frames.idle(4, |ui| {
        seen = with_env(
            ui,
            |o| o.direction = Some(direction),
            |ui| {
                match around {
                    Around::Halves(align) => Grid::new(&HALVES).fill().cells(align).show(ui, |ui, _| cells(ui)).inner,
                    Around::ContentColumn => Grid::new(&CONTENT_FIRST).fill().show(ui, |ui, _| cells(ui)).inner,
                    Around::SpreadRow => Row::new().align(RowAlign::SpaceBetween).fill_width().show(ui, |ui, _| cells(ui)).inner,
                }
                .unwrap_or(Rect::NOTHING)
            },
        );
    });
    seen
}

/// Regression: a memoized line in a grid cell sat at the cell's top at its text's own width, while the same line shown
/// directly takes the cell's width at the middle of the row (under `CellAlign::Center`) or at its top (under
/// `CellAlign::Top`). A memoized view moves by whole pixels, so its middle lies within half a pixel of the direct one's.
#[trial]
fn a_memoized_line_lands_where_a_direct_one_does() {
    let places = [Around::Halves(CellAlign::Center), Around::Halves(CellAlign::Top), Around::ContentColumn, Around::SpreadRow];
    let mut off = Vec::new();
    for around in places {
        for direction in [Direction::Ltr, Direction::Rtl] {
            let direct = line_beside_a_stack(around, direction, false);
            assert!(direct.is_positive(), "{around:?} {direction:?}: the line is placed: {direct:?}");
            let memoized = line_beside_a_stack(around, direction, true);
            let lands = memoized.x_range() == direct.x_range()
                && memoized.height() == direct.height()
                && (memoized.center().y - direct.center().y).abs() <= SLACK;
            if !lands {
                off.push(format!("{around:?} {direction:?}: memoized {memoized:?}, direct {direct:?}"));
            }
        }
    }
    assert!(off.is_empty(), "a memoized line lands where a direct one does:\n{}", off.join("\n"));
}

/// Where a line of text lands in a wrapping row, after a stack of four lines shown directly or, with `memo`, in a
/// `MemoView`, in the last of four frames.
fn line_after_a_stack(memo: bool) -> Rect {
    let mut frames = Frames::new();
    let mut seen = Rect::NOTHING;
    frames.idle(4, |ui| {
        Row::new().wrap(true).fill_width().show(ui, |ui, _| {
            if memo {
                let _ = MemoView::new("four lines", (), four_lines).show(ui);
            } else {
                four_lines(&mut (), ui);
            }
            seen = line(&mut (), ui);
        });
    });
    seen
}

/// Regression: a memoized view in a wrapping row did not count on its line, so a line after a memoized stack sat at the
/// top of a line as short as itself instead of at the middle of the line the stack makes tall.
#[trial]
fn a_line_after_a_memoized_stack_in_a_wrapping_row_sits_at_the_lines_middle() {
    let direct = line_after_a_stack(false);
    assert!(direct.is_positive(), "the line is placed: {direct:?}");
    assert_eq!(line_after_a_stack(true), direct, "a line after a memoized stack lands where it lands after a direct one");
}

/// Where a memoized line keyed `key` and the block 400 tall beside it land in a grid cell under a block 150 tall, in a
/// body that scrolls in a view 300 by 200 at the origin, with a block below the grid to scroll past it, in a frame
/// carrying `events`; `None` for a line out of view.
fn scrolled_cell(frames: &mut Frames, key: &str, events: Vec<egui::Event>) -> (Option<Rect>, Rect, Rect) {
    let mut seen = (None, Rect::NOTHING, Rect::NOTHING);
    frames.frame(events, |ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
            Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                seen.2 = cx.rect;
                let _ = Block::new(Vec2::new(100.0, 150.0)).show(ui);
                Grid::new(&HALVES).fill().show(ui, |ui, _| {
                    seen.0 = MemoView::new(key, (), line).show(ui);
                    seen.1 = Block::new(Vec2::new(100.0, 400.0)).show(ui).rect;
                });
                let _ = Block::new(Vec2::new(100.0, 1000.0)).show(ui);
            });
        });
    });
    seen
}

/// Regression: a memoized line that first shows in a centered grid cell whose row's top is scrolled above the view was
/// decided out of view by its place at the cell's top, though it shows at the middle of the row, which is in view.
#[trial]
fn a_new_memoized_line_in_a_centered_cell_runs_when_the_rows_middle_is_in_view() {
    let mut frames = Frames::new();
    for _ in 0..3 {
        scrolled_cell(&mut frames, "first", vec![]);
    }
    let view = scrolled_cell(&mut frames, "first", vec![]).2;
    scrolled_cell(&mut frames, "first", vec![pointer::moved(view.center())]);
    scrolled_cell(&mut frames, "first", vec![pointer::wheel(-200.0)]);
    let mut seen = (None, Rect::NOTHING, Rect::NOTHING);
    for _ in 0..3 {
        seen = scrolled_cell(&mut frames, "second", vec![]);
    }
    let (line, tall, view) = seen;
    assert!(tall.top() < view.top() && view.contains(tall.center()), "the row's top is above the view and its middle in it: {tall:?} {view:?}");
    let line = line.expect("the new line in view runs");
    assert!((line.center().y - tall.center().y).abs() <= SLACK, "the new line {line:?} sits at the middle of the row {tall:?}");
}

/// Where a short memoized line and a cell-wide block below it land in a wide grid that scrolls horizontally, together
/// with the view, in a frame carrying `events` under `direction`.
fn horizontally_scrolled_cell(frames: &mut Frames, direction: Direction, events: Vec<egui::Event>) -> (Option<Rect>, Rect, Rect) {
    let mut seen = (None, Rect::NOTHING, Rect::NOTHING);
    frames.frame(events, |ui| {
        with_env(
            ui,
            |o| o.direction = Some(direction),
            |ui| {
                in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
                    Stack::new().fill().scroll(Scroll::horizontal()).show(ui, |ui, cx| {
                        seen.2 = cx.rect;
                        Grid::new(&[ColumnWidth::Fixed(600.0)]).cells(CellAlign::Center).show(ui, |ui, _| {
                            seen.0 = MemoView::new("line", (), line).show(ui);
                            seen.1 = Block::new(Vec2::new(600.0, 20.0)).show(ui).rect;
                        });
                    });
                });
            },
        );
    });
    seen
}

/// Regression: a short memoized line in a wide centered grid cell was skipped when the cell's start edge scrolled
/// out of view even while the cell's middle remained visible. The visibility rect spans the cell in either direction.
#[trial]
fn a_memoized_line_runs_when_its_cells_start_is_out_of_view_and_its_middle_is_in_view() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut frames = Frames::new();
        for _ in 0..4 {
            horizontally_scrolled_cell(&mut frames, direction, vec![]);
        }
        let view = horizontally_scrolled_cell(&mut frames, direction, vec![]).2;
        horizontally_scrolled_cell(&mut frames, direction, vec![pointer::moved(view.center())]);
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(if direction == Direction::Rtl { 200.0 } else { -200.0 }, 0.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        };
        horizontally_scrolled_cell(&mut frames, direction, vec![wheel]);
        let mut seen = (None, Rect::NOTHING, Rect::NOTHING);
        for _ in 0..3 {
            seen = horizontally_scrolled_cell(&mut frames, direction, vec![]);
        }
        let (line, cell, view) = seen;
        let start_outside = if direction == Direction::Rtl { cell.right() > view.right() } else { cell.left() < view.left() };
        assert!(
            start_outside && view.x_range().contains(cell.center().x),
            "{direction:?}: the start is outside and the middle visible: {cell:?} {view:?}"
        );
        let line = line.expect("the memoized line in the visible cell runs");
        assert_eq!(line.x_range(), cell.x_range(), "{direction:?}: the line takes its cell's width");
    }
}

/// A memoized view in a wrapping row inside a horizontally scrolling body replays on idle frames in either direction.
#[trial]
fn a_memoized_view_in_a_horizontally_scrolling_wrapping_row_replays_on_idle_frames() {
    use craft_ui::testing::{MemoRun, last_pass_memo_runs};

    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut frames = Frames::new();
        let scene = |ui: &mut Ui| {
            with_env(
                ui,
                |o| o.direction = Some(direction),
                |ui| {
                    in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
                        Stack::new().fill().scroll(Scroll::horizontal()).show(ui, |ui, _| {
                            Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                                let _ = MemoView::new("scrolling line", (), line).show(ui);
                            });
                        });
                    });
                },
            );
        };
        frames.idle(4, scene);
        for frame in 0..3 {
            frames.frame(vec![], scene);
            let runs = last_pass_memo_runs(&frames.ctx);
            assert!(!runs.is_empty(), "{direction:?} frame {frame}: the view has a replay record");
            assert!(runs.iter().all(|run| run.2 == MemoRun::Replayed), "{direction:?} frame {frame}: the idle view replays: {runs:?}");
        }
    }
}

/// A block `width` wide, shown directly or as a memoized view's content.
fn block_of(width: &mut u32, ui: &mut Ui) -> Rect {
    Block::new(Vec2::new(*width as f32, 20.0)).show(ui).rect
}

/// Where the third of three blocks and a short block after it land in a wrapping row 800 wide, and the row's rect, in
/// the last of four frames with the third block 300 wide and then in the last of four with it 100 wide, the first two
/// 300 wide; with the third block shown directly or, with `memo`, in a `MemoView`.
fn blocks_past_the_line(memo: bool) -> Vec<[Rect; 3]> {
    let mut frames = Frames::new();
    let mut seen = Vec::new();
    for width in [300, 100] {
        let mut last = [Rect::NOTHING; 3];
        frames.idle(4, |ui| {
            let row = Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                for _ in 0..2 {
                    let _ = block_of(&mut 300, ui);
                }
                let third =
                    if memo { MemoView::new("third", width, block_of).show(ui).unwrap_or(Rect::NOTHING) } else { block_of(&mut { width }, ui) };
                (third, Block::new(Vec2::new(100.0, 20.0)).show(ui).rect)
            });
            if let Some((third, after)) = row.inner {
                last = [third, after, row.output.rect];
            }
        });
        seen.push(last);
    }
    seen
}

/// Regression: a memoized view that does not fit the rest of a wrapping row's line stayed on that line, past the row's
/// end, while the same block shown directly goes on the next line, and so does the block after it. Narrowed to fit, it
/// comes back to the first line, and the row is one line tall.
#[trial]
fn a_memoized_view_too_wide_for_the_rest_of_a_line_goes_on_the_next_one() {
    let direct = blocks_past_the_line(false);
    assert!(direct.iter().flatten().all(|rect| rect.is_positive()), "the blocks are placed: {direct:?}");
    assert!(direct[0][0].min.y > 0.0, "the direct third block 300 wide goes on the second line: {direct:?}");
    assert!(direct[1][0].min.y <= 0.0, "the direct third block 100 wide stays on the first line: {direct:?}");
    assert_eq!(blocks_past_the_line(true), direct, "a memoized third block, the block after it and the row land as direct ones do");
}

/// The changing block, the shorter block after it and the wrapping row, in the last wide frame and each narrow frame.
fn narrowing_block_on_a_line(memo: bool) -> Vec<[Rect; 3]> {
    let mut frames = Frames::new();
    let mut seen = Vec::new();
    for (frame, width) in [150, 150, 150, 150, 50, 50, 50, 50].into_iter().enumerate() {
        let mut last = [Rect::NOTHING; 3];
        frames.frame(vec![], |ui| {
            in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
                let row = Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                    let _ = block_of(&mut 200, ui);
                    let changing =
                        if memo { MemoView::new("block", width, block_of).show(ui).unwrap_or(Rect::NOTHING) } else { block_of(&mut { width }, ui) };
                    (changing, Block::new(Vec2::new(30.0, 10.0)).show(ui).rect)
                });
                if let Some((changing, after)) = row.inner {
                    last = [changing, after, row.output.rect];
                }
            });
        });
        if frame >= 3 {
            seen.push(last);
        }
    }
    seen
}

/// A memoized block that narrows to fit the current line matches a direct block immediately and in later frames,
/// including the shorter following block's vertical alignment and the row's extent.
#[trial]
fn a_narrowed_memoized_block_returns_to_the_current_line_in_the_first_frame() {
    let direct = narrowing_block_on_a_line(false);
    let memoized = narrowing_block_on_a_line(true);
    assert!(direct.iter().flatten().all(|rect| rect.is_positive()), "the blocks and row are placed: {direct:?}");
    assert!(direct[0][0].top() > direct[1][0].top(), "the narrowed block moves from the second line to the first: {direct:?}");
    assert!(direct[1][1].top() > direct[1][0].top(), "the shorter following block sits below the line's top: {direct:?}");
    for (frame, (memoized, direct)) in memoized.iter().zip(&direct).enumerate() {
        assert_eq!(memoized, direct, "frame {frame}: the changing block, following block and row match");
    }
}

/// Where a paragraph lands after a sibling `width` wide in a wrapping row.
fn paragraph_after_a_block(memo: bool, width: f32) -> Rect {
    fn paragraph(_: &mut (), ui: &mut Ui) -> Rect {
        Text::new("Several words that fit a full line but need to wrap in the space after the block").show(ui).rect
    }
    let mut frames = Frames::new();
    let mut seen = Rect::NOTHING;
    frames.idle(4, |ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 300.0)), |ui| {
            Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                let _ = Block::new(Vec2::new(width, 20.0)).show(ui);
                seen = if memo { MemoView::new("paragraph", (), paragraph).show(ui).unwrap_or(Rect::NOTHING) } else { paragraph(&mut (), ui) };
            });
        });
    });
    seen
}

/// Regression: content that wraps in the rest of a line measures at the full line width and moves as a unit, whether
/// shown directly or in a memoized view.
#[trial]
fn a_memoized_paragraph_wraps_where_a_direct_one_does() {
    let direct = paragraph_after_a_block(false, 250.0);
    assert!(direct.is_positive() && direct.top() > 20.0, "the paragraph starts on the next line: {direct:?}");
    assert_eq!(paragraph_after_a_block(true, 250.0), direct, "the paragraph takes the same line and room");
}

/// Regression: an oversized sibling does not widen the room in which memoized text measures beyond the width
/// offered to the wrapping row. The paragraph wraps and lands as it does when shown directly.
#[trial]
fn a_memoized_paragraph_keeps_the_offered_width_after_an_oversized_sibling() {
    let direct = paragraph_after_a_block(false, 900.0);
    assert!(direct.is_positive() && direct.width() <= 300.0 && direct.top() > 20.0, "the direct paragraph wraps below the block: {direct:?}");
    assert_eq!(paragraph_after_a_block(true, 900.0), direct, "the memoized paragraph takes the same line and room");
}

/// The changing memoized block, its preceding sibling and the viewport in a vertically scrolling wrapping row.
/// `warm` shows the memoized block outside the viewport to establish its extent before scrolling.
fn scrolled_wrapping_block(frames: &mut Frames, width: u32, warm: bool, events: Vec<egui::Event>) -> (Option<Rect>, Rect, Rect) {
    let mut seen = (None, Rect::NOTHING, Rect::NOTHING);
    frames.frame(events, |ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
            Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                seen.2 = cx.rect;
                let _ = Block::new(Vec2::new(100.0, 450.0)).show(ui);
                Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                    seen.1 = Block::new(Vec2::new(200.0, 100.0)).show(ui).rect;
                    let view = MemoView::new("changing block", width, block_of);
                    seen.0 = if warm { view.shown_out_of_view().show(ui) } else { view.show(ui) };
                });
                let _ = Block::new(Vec2::new(100.0, 1000.0)).show(ui);
            });
        });
    });
    seen
}

/// Regression: a memoized block whose old second line is below the viewport still runs when new props let it fit
/// the visible first line of a vertically scrolled wrapping row.
#[trial]
fn a_narrowed_memoized_block_is_visible_when_only_its_new_line_is_in_view() {
    let mut frames = Frames::new();
    for _ in 0..4 {
        scrolled_wrapping_block(&mut frames, 150, true, vec![]);
    }
    let view = scrolled_wrapping_block(&mut frames, 150, true, vec![]).2;
    scrolled_wrapping_block(&mut frames, 150, true, vec![pointer::moved(view.center())]);
    scrolled_wrapping_block(&mut frames, 150, true, vec![pointer::wheel(-300.0)]);
    let mut wide = (None, Rect::NOTHING, Rect::NOTHING);
    for _ in 0..4 {
        wide = scrolled_wrapping_block(&mut frames, 150, true, vec![]);
    }
    let old = wide.0.expect("the warm run places the wide block");
    assert!(wide.2.intersects(wide.1) && old.top() > wide.2.bottom(), "only the first line meets the viewport: {wide:?}");
    assert!(wide.1.top() > wide.2.top() && wide.1.top() < 450.0, "the row has scrolled toward the viewport: {wide:?}");
    for frame in 0..4 {
        let (block, first, view) = scrolled_wrapping_block(&mut frames, 50, false, vec![]);
        let block = block.expect("the narrowed block on the visible first line runs");
        assert!(view.intersects(block), "frame {frame}: the narrowed block is visible: {block:?} {view:?}");
        assert!(block.top() < first.bottom() && block.width() < old.width(), "frame {frame}: the new props fit on the first line: {block:?}");
    }
}

/// The second block, its preceding sibling and the viewport in a vertically scrolling wrapping row, with the second
/// block shown directly or, with `memo`, in a new memoized view.
fn new_scrolled_wrapping_block(frames: &mut Frames, memo: bool, events: Vec<egui::Event>) -> (Option<Rect>, Rect, Rect) {
    let mut seen = (None, Rect::NOTHING, Rect::NOTHING);
    frames.frame(events, |ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
            Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                seen.2 = cx.rect;
                let _ = Block::new(Vec2::new(100.0, 450.0)).show(ui);
                Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                    seen.1 = Block::new(Vec2::new(200.0, 100.0)).show(ui).rect;
                    seen.0 = if memo { MemoView::new("new block", 150, block_of).show(ui) } else { Some(block_of(&mut 150, ui)) };
                });
                let _ = Block::new(Vec2::new(100.0, 1000.0)).show(ui);
            });
        });
    });
    seen
}

/// A new memoized block runs when the first line is above the viewport and lands on the visible second line where
/// a direct block of the same size lands.
#[trial]
fn a_new_memoized_block_runs_when_only_the_next_wrapped_line_is_in_view() {
    let mut frames = Frames::new();
    for _ in 0..4 {
        new_scrolled_wrapping_block(&mut frames, false, vec![]);
    }
    let (block, first, view) = new_scrolled_wrapping_block(&mut frames, false, vec![]);
    let block = block.expect("the direct block is placed before scrolling");
    let scroll = (first.bottom() + block.top()) / 2.0 - view.top();
    new_scrolled_wrapping_block(&mut frames, false, vec![pointer::moved(view.center())]);
    new_scrolled_wrapping_block(&mut frames, false, vec![pointer::wheel(-scroll)]);
    let mut direct = (None, Rect::NOTHING, Rect::NOTHING);
    for _ in 0..4 {
        direct = new_scrolled_wrapping_block(&mut frames, false, vec![]);
    }
    let (block, first, view) = direct;
    let block = block.expect("the direct block is placed");
    assert!(first.bottom() < view.top(), "the first line is above the viewport: {first:?} {view:?}");
    assert!(block.top() > first.bottom() && view.contains_rect(block), "the direct block wraps into the viewport: {block:?} {first:?} {view:?}");
    for frame in 0..4 {
        let (memoized, _, _) = new_scrolled_wrapping_block(&mut frames, true, vec![]);
        let memoized = memoized.expect("the new memoized block on the visible second line runs");
        assert_eq!(memoized, block, "frame {frame}: the memoized block lands where the direct block does");
    }
}

/// Shows many measured rows, reporting which memoized cells are shown and where the view and rows lie.
fn many_scrolled_cells(frames: &mut Frames, events: Vec<egui::Event>) -> (Vec<bool>, Vec<Rect>, Rect) {
    let mut seen = (vec![false; 60], vec![Rect::NOTHING; 60], Rect::NOTHING);
    frames.frame(events, |ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
            Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                seen.2 = cx.rect;
                Grid::new(&HALVES).fill().show(ui, |ui, _| {
                    for row in 0..60 {
                        seen.0[row] = MemoView::new(row, (), line).show(ui).is_some();
                        seen.1[row] = Block::new(Vec2::new(100.0, 40.0)).show(ui).rect;
                    }
                });
            });
        });
    });
    seen
}

/// Memoized cells far above and below a scrolled grid's view stay culled across sizing and real runs.
#[trial]
fn memoized_cells_far_above_and_below_a_scrolled_grid_do_not_run() {
    let mut frames = Frames::new();
    for _ in 0..4 {
        many_scrolled_cells(&mut frames, vec![]);
    }
    let view = many_scrolled_cells(&mut frames, vec![]).2;
    many_scrolled_cells(&mut frames, vec![pointer::moved(view.center())]);
    many_scrolled_cells(&mut frames, vec![pointer::wheel(-1000.0)]);
    let mut seen = (Vec::new(), Vec::new(), Rect::NOTHING);
    for _ in 0..4 {
        seen = many_scrolled_cells(&mut frames, vec![]);
    }
    assert!(seen.1[0].bottom() < seen.2.top() && seen.1[59].top() > seen.2.bottom(), "end rows are outside the view");
    assert!(!seen.0[0] && !seen.0[59], "cells far outside the view do not run: {:?}", seen.0);
    assert!(seen.0.iter().any(|shown| *shown), "cells in view still run");
}

/// Regression: a held press in a widened child's rect keeps running its view, even after pointer sensing settles.
#[trial]
fn a_held_press_in_the_widened_part_of_a_cell_keeps_its_view_running() {
    use craft_ui::testing::{MemoRun, last_pass_memo_runs};

    let mut frames = Frames::new();
    let mut cell = Rect::NOTHING;
    let mut scene = |ui: &mut Ui| {
        Grid::new(&[ColumnWidth::Fixed(300.0)]).show(ui, |ui, _| {
            cell = MemoView::new("press cell", (), line).show(ui).unwrap_or(Rect::NOTHING);
        });
    };
    frames.idle(4, &mut scene);
    assert!(last_pass_memo_runs(&frames.ctx).iter().all(|run| run.2 == MemoRun::Replayed), "the idle view replays");
    assert!(cell.width() > 200.0, "the short line takes its wide cell: {cell:?}");
    let at = cell.right_center() - Vec2::new(10.0, 0.0);
    let scene = |ui: &mut Ui| {
        Grid::new(&[ColumnWidth::Fixed(300.0)]).show(ui, |ui, _| {
            let _ = MemoView::new("press cell", (), line).show(ui);
        });
    };
    frames.frame(vec![pointer::moved(at), pointer::press(at)], scene);
    frames.idle(4, scene);
    let runs = last_pass_memo_runs(&frames.ctx);
    assert!(runs.iter().any(|run| run.2 == MemoRun::Ran), "the held press runs the view: {runs:?}");
}
