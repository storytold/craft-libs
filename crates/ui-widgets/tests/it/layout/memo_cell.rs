//! A memoized view in a `Grid` cell or a `Row` lands where the same content shown directly there does.

use craft_behavior::ColumnWidth;
use craft_ui::contract::{LeastWidth, MemoView, Scroll, Show as _, ShowContainer as _, WrapWidth};
use craft_ui::display::Text;
use craft_ui::layout::{CellAlign, RowAlign};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::runtime::env::{Direction, Env, with_env};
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

#[trial]
fn memoized_grid_fill_does_not_overlap_another_child_in_its_view() {
    fn two_children(_: &mut (), ui: &mut Ui) -> (Rect, Rect) {
        let fill = fill_stack(&mut (), ui);
        let sibling = Block::new(Vec2::new(48.0, 22.0)).show(ui).rect;
        (fill, sibling)
    }

    let mut frames = Frames::new();
    let mut seen = None;
    frames.idle(4, |ui| {
        Grid::new(&HALVES).cells(CellAlign::Top).show(ui, |ui, _| {
            seen = MemoView::new("fill and sibling", (), two_children).show(ui);
            Block::new(Vec2::new(100.0, 160.0)).show(ui);
        });
    });
    let (fill, sibling) = seen.expect("the cell is visible");
    assert!(fill.is_positive() && sibling.is_positive());
    assert!(fill.bottom() <= sibling.top() + SLACK, "the fill stack {fill:?} must stop before its sibling {sibling:?}");
}

#[trial]
fn memoized_grid_fill_stops_stretching_when_a_sibling_appears_at_the_same_natural_height() {
    use craft_ui::contract::{Props as _, Sizing};

    fn changed_content(two: &mut bool, ui: &mut Ui) -> (Rect, Option<Rect>) {
        let height = if *two { 20.0 } else { 44.0 };
        let fill = Stack::new()
            .sizing(Sizing::Fill)
            .show(ui, |ui, _| {
                Block::new(Vec2::new(32.0, height)).show(ui);
            })
            .output
            .rect;
        let sibling = two.then(|| Block::new(Vec2::new(32.0, 20.0)).show(ui).rect);
        (fill, sibling)
    }

    let mut frames = Frames::new();
    let show = |frames: &mut Frames, two| {
        let mut seen = None;
        frames.frame(vec![], |ui| {
            Grid::new(&HALVES).cells(CellAlign::Top).show(ui, |ui, _| {
                seen = MemoView::new("changing fill", two, changed_content).show(ui);
                Block::new(Vec2::new(100.0, 160.0)).show(ui);
            });
        });
        seen.expect("the cell is visible")
    };
    for _ in 0..3 {
        show(&mut frames, false);
    }
    assert!(show(&mut frames, false).0.height() > 140.0);
    let (fill, sibling) = show(&mut frames, true);
    let sibling = sibling.expect("the new sibling is shown immediately");
    assert!(fill.bottom() <= sibling.top() + SLACK, "the fill {fill:?} must stop before the new child {sibling:?}");
}

#[trial]
fn memoized_grid_fill_keeps_running_during_a_press_below_its_natural_height() {
    use craft_ui::testing::{MemoRun, last_pass_memo_runs};

    fn show(ui: &mut Ui) -> Option<Rect> {
        let mut fill = None;
        Grid::new(&HALVES).cells(CellAlign::Top).show(ui, |ui, _| {
            fill = MemoView::new("press lower fill", (), fill_stack).show(ui);
            Block::new(Vec2::new(100.0, 160.0)).show(ui);
        });
        fill
    }

    let mut frames = Frames::new();
    let mut seen = None;
    frames.idle(4, |ui| seen = show(ui));
    let fill = seen.expect("the cell is visible");
    assert!(fill.height() > 140.0, "{fill:?}");
    let at = fill.center_bottom() - Vec2::new(0.0, 10.0);
    frames.frame(vec![pointer::moved(at), pointer::press(at)], |ui| {
        show(ui);
    });
    frames.idle(4, |ui| {
        show(ui);
    });
    let runs = last_pass_memo_runs(&frames.ctx);
    assert!(runs.iter().any(|run| run.2 == MemoRun::Ran), "the held press keeps the stretched portion live: {runs:?}");
}

#[trial]
fn memoized_grid_fill_stays_visible_when_scrolled_past_its_natural_height() {
    fn content(fill: &mut bool, ui: &mut Ui) -> Rect {
        if *fill { fill_stack(&mut (), ui) } else { Block::new(Vec2::new(100.0, 20.0)).show(ui).rect }
    }

    fn show(frames: &mut Frames, stretched: bool, events: Vec<egui::Event>) -> (Option<Rect>, Rect, Rect) {
        let (mut fill, mut row, mut view) = (None, Rect::NOTHING, Rect::NOTHING);
        frames.frame(events, |ui| {
            in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
                Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                    view = cx.rect;
                    Grid::new(&HALVES).cells(CellAlign::Top).show(ui, |ui, _| {
                        fill = MemoView::new("scroll lower fill", stretched, content).show(ui);
                        row = Block::new(Vec2::new(100.0, 400.0)).show(ui).rect;
                    });
                    Block::new(Vec2::new(100.0, 500.0)).show(ui);
                });
            });
        });
        (fill, row, view)
    }

    for initial_fill in [true, false] {
        let mut frames = Frames::new();
        for _ in 0..3 {
            show(&mut frames, initial_fill, vec![]);
        }
        let (_, _, view) = show(&mut frames, initial_fill, vec![]);
        show(&mut frames, initial_fill, vec![pointer::moved(view.center())]);
        show(&mut frames, initial_fill, vec![pointer::wheel(-170.0)]);
        if !initial_fill {
            assert!(show(&mut frames, false, vec![]).0.is_none(), "the short cell has scrolled out of view");
        }
        let (fill, row, view) = show(&mut frames, true, vec![]);
        assert!(row.top() + 20.0 < view.top() && row.bottom() > view.top(), "{row:?} in {view:?}");
        assert!(fill.is_some_and(|fill| fill.intersect(view).is_positive()), "the lower half of the Fill is visible: {fill:?}");
    }
}

#[trial]
fn memoized_grid_fill_rechecks_a_wider_column_with_the_same_props() {
    fn content(_: &mut (), ui: &mut Ui) -> Rect {
        if ui.available_width() >= 145.0 { fill_stack(&mut (), ui) } else { Block::new(Vec2::new(80.0, 20.0)).show(ui).rect }
    }

    fn show(frames: &mut Frames, wide: bool, events: Vec<egui::Event>) -> (Option<Rect>, Rect) {
        const NARROW: &[ColumnWidth] = &[ColumnWidth::Fixed(100.0), ColumnWidth::Fixed(100.0)];
        const WIDE: &[ColumnWidth] = &[ColumnWidth::Fixed(175.0), ColumnWidth::Fixed(100.0)];
        let (mut fill, mut view) = (None, Rect::NOTHING);
        let columns = if wide { WIDE } else { NARROW };
        frames.frame(events, |ui| {
            in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(340.0, 200.0)), |ui| {
                Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                    view = cx.rect;
                    Grid::new(columns).cells(CellAlign::Top).show(ui, |ui, _| {
                        fill = MemoView::new("width-dependent fill", (), content).show(ui);
                        Block::new(Vec2::new(100.0, 400.0)).show(ui);
                    });
                    Block::new(Vec2::new(100.0, 500.0)).show(ui);
                });
            });
        });
        (fill, view)
    }

    let mut frames = Frames::new();
    for _ in 0..3 {
        show(&mut frames, false, vec![]);
    }
    let (short, view) = show(&mut frames, false, vec![]);
    assert!(short.is_some_and(|rect| rect.height() < 30.0));
    show(&mut frames, false, vec![pointer::moved(view.center())]);
    show(&mut frames, false, vec![pointer::wheel(-170.0)]);
    assert!(show(&mut frames, false, vec![]).0.is_none());
    let (fill, view) = show(&mut frames, true, vec![]);
    assert!(fill.is_some_and(|rect| rect.intersect(view).is_positive()), "the wider cell fills the visible part of its row: {fill:?}");
}

#[trial]
fn a_partly_clipped_centered_fill_does_not_become_the_scroll_anchor() {
    fn marker(_: &mut (), ui: &mut Ui) -> Rect {
        Block::new(Vec2::new(90.0, 24.0)).show(ui).rect
    }

    fn show(frames: &mut Frames, height: f32, events: Vec<egui::Event>) -> (Option<Rect>, Option<Rect>, Rect) {
        let (mut fill, mut next, mut view) = (None, None, Rect::NOTHING);
        frames.frame(events, |ui| {
            in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(340.0, 270.0)), |ui| {
                Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                    view = cx.rect;
                    Grid::new(&HALVES).cells(CellAlign::Center).show(ui, |ui, _| {
                        fill = MemoView::new("clipped fill", (), fill_stack).show(ui);
                        Block::new(Vec2::new(100.0, height)).show(ui);
                    });
                    next = MemoView::new("first child that starts in view", (), marker).show(ui);
                    Block::new(Vec2::new(100.0, 500.0)).show(ui);
                });
            });
        });
        (fill, next, view)
    }

    let mut frames = Frames::new();
    for _ in 0..3 {
        show(&mut frames, 250.0, vec![]);
    }
    let (_, _, view) = show(&mut frames, 250.0, vec![]);
    show(&mut frames, 250.0, vec![pointer::moved(view.center())]);
    show(&mut frames, 250.0, vec![pointer::wheel(-84.0)]);
    let (fill, next, view) = show(&mut frames, 250.0, vec![]);
    let fill = fill.expect("the clipped Fill is drawn");
    let next = next.expect("the following child is in view");
    assert!(fill.top() < view.top() && fill.bottom() > view.top());
    assert!(next.top() > view.top() && next.bottom() < view.bottom());
    // Measuring the taller row and applying its scroll adjustment can use consecutive frames.
    show(&mut frames, 300.0, vec![]);
    let (_, after, _) = show(&mut frames, 300.0, vec![]);
    assert!(
        after.is_some_and(|after| (after.top() - next.top()).abs() <= SLACK),
        "the first fully visible child stays in place: {next:?} then {after:?}"
    );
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

fn fill_stack(_: &mut (), ui: &mut Ui) -> Rect {
    use craft_ui::contract::{Props as _, Sizing};

    Stack::new()
        .sizing(Sizing::Fill)
        .show(ui, |ui, _| {
            Block::new(Vec2::new(32.0, 20.0)).show(ui);
        })
        .output
        .rect
}

#[trial]
fn a_memoized_fill_stack_takes_the_same_grid_row_height_as_direct() {
    use craft_ui::testing::{MemoRun, last_frame_memo_runs};

    let sample = |align, memoized| {
        let mut frames = Frames::new();
        let mut samples = Vec::new();
        for height in [64.0, 112.0, 76.0] {
            let mut seen = (Rect::NOTHING, Rect::NOTHING);
            frames.idle(4, |ui| {
                Grid::new(&HALVES).cells(align).show(ui, |ui, _| {
                    seen.0 = if memoized {
                        MemoView::new("fill stack", (), fill_stack).show(ui).unwrap_or(Rect::NOTHING)
                    } else {
                        fill_stack(&mut (), ui)
                    };
                    seen.1 = Block::new(Vec2::new(100.0, height)).show(ui).rect;
                });
            });
            if memoized {
                assert!(last_frame_memo_runs(&frames.ctx).into_iter().any(|(_, _, run)| run == MemoRun::Replayed));
            }
            samples.push(seen);
        }
        samples
    };

    for align in [CellAlign::Center, CellAlign::Top] {
        let direct = sample(align, false);
        let memoized = sample(align, true);
        for ((direct_fill, direct_sibling), (memo_fill, memo_sibling)) in direct.into_iter().zip(memoized) {
            assert!(direct_sibling.is_positive() && memo_sibling.is_positive(), "both siblings must be placed");
            assert!((direct_fill.top() - direct_sibling.top()).abs() <= SLACK, "direct Fill starts at the row top");
            assert!((direct_fill.bottom() - direct_sibling.bottom()).abs() <= SLACK, "direct Fill reaches the row bottom");
            assert!(memo_fill.is_positive(), "the memoized Fill must be placed: {memo_fill:?}");
            assert!((memo_fill.top() - memo_sibling.top()).abs() <= SLACK, "{align:?}: {memo_fill:?} starts at the top of {memo_sibling:?}");
            assert!((memo_fill.bottom() - memo_sibling.bottom()).abs() <= SLACK, "{align:?}: {memo_fill:?} reaches the bottom of {memo_sibling:?}");
        }
    }
}

/// Where a line of text lands in the first cell of a grid whose first column takes its content's width, above a wider
/// block in that column, in `direction`, in the last of four frames: shown directly or, with `memo`, in a `MemoView`.
fn line_above_a_wider_block(direction: Direction, memo: bool) -> Rect {
    let mut frames = Frames::new();
    let mut seen = Rect::NOTHING;
    frames.idle(4, |ui| {
        with_env(
            ui,
            |o| o.direction = Some(direction),
            |ui| {
                Grid::new(&CONTENT_FIRST).fill().show(ui, |ui, _| {
                    seen = if memo { MemoView::new("line", (), line).show(ui).unwrap_or(Rect::NOTHING) } else { line(&mut (), ui) };
                    let _ = Block::new(Vec2::new(20.0, 20.0)).show(ui);
                    let _ = Block::new(Vec2::new(150.0, 20.0)).show(ui);
                    let _ = Block::new(Vec2::new(20.0, 20.0)).show(ui);
                });
            },
        );
    });
    seen
}

/// A memoized line in a content column takes the column's width when a wider block below it sets that width, as the
/// line shown directly does. A memoized view moves by whole pixels, so its middle lies within half a pixel of the
/// direct one's.
#[trial]
fn a_memoized_line_takes_the_width_a_wider_row_gives_its_content_column() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let direct = line_above_a_wider_block(direction, false);
        assert_eq!(direct.width(), 150.0, "{direction:?}: the direct line takes its column's width: {direct:?}");
        let memoized = line_above_a_wider_block(direction, true);
        assert_eq!(memoized.x_range(), direct.x_range(), "{direction:?}: the memoized line spans the direct one: {memoized:?} {direct:?}");
        assert!(
            memoized.height() == direct.height() && (memoized.center().y - direct.center().y).abs() <= SLACK,
            "{direction:?}: the memoized line sits where the direct one does: {memoized:?} {direct:?}"
        );
    }
}

/// A block that records the rect it returns in each run of its content, and whether the run measures.
fn observed_content_block(width: &mut u32, ui: &mut Ui) {
    let rect = block_of(width, ui);
    let measuring = craft_ui::testing::is_measuring(ui.ctx());
    ui.ctx().data_mut(|data| {
        data.get_temp_mut_or_default::<Vec<(bool, Rect)>>(egui::Id::unique("content cell rects")).push((measuring, rect));
    });
}

/// The rects observed inside a content cell in its first frame and the first frame after its block grows.
fn growing_content_column(direction: Direction, memo: bool) -> Vec<Vec<(bool, Rect)>> {
    let mut frames = Frames::new();
    let mut seen = Vec::new();
    let observations = egui::Id::unique("content cell rects");
    for (frame, width) in [40, 40, 40, 40, 180].into_iter().enumerate() {
        frames.ctx.data_mut(|data| data.insert_temp(observations, Vec::<(bool, Rect)>::new()));
        frames.frame(vec![], |ui| {
            with_env(
                ui,
                |o| o.direction = Some(direction),
                |ui| {
                    in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
                        Grid::new(&CONTENT_FIRST).fill().show(ui, |ui, _| {
                            if memo {
                                let _ = MemoView::new("growing content cell", width, observed_content_block).show(ui);
                            } else {
                                observed_content_block(&mut { width }, ui);
                            }
                            let _ = Block::new(Vec2::new(20.0, 20.0)).show(ui);
                        });
                    });
                },
            );
        });
        if frame == 0 || frame == 4 {
            seen.push(frames.ctx.data(|data| data.get_temp::<Vec<(bool, Rect)>>(observations).unwrap_or_default()));
        }
    }
    seen
}

/// In a content column, every real run of a memoized view's direct child gives it the rect the same child shown
/// directly takes, in the first frame and in the frame new props widen it.
#[trial]
fn a_memoized_content_cell_grows_with_its_direct_child() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let direct = growing_content_column(direction, false);
        let memoized = growing_content_column(direction, true);
        for (frame, (direct, memoized)) in direct.iter().zip(&memoized).enumerate() {
            let direct = direct.iter().rev().find(|(measuring, _)| !measuring).expect("the direct child has a real run").1;
            assert!(direct.is_positive(), "{direction:?} frame {frame}: the direct child is placed: {direct:?}");
            let real: Vec<Rect> = memoized.iter().filter(|(measuring, _)| !measuring).map(|(_, rect)| *rect).collect();
            assert!(!real.is_empty(), "{direction:?} frame {frame}: the memoized content really runs");
            assert!(
                real.iter().all(|rect| *rect == direct),
                "{direction:?} frame {frame}: the real child lands where the direct child does: {real:?} {direct:?}"
            );
        }
    }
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

/// What a memoized view's content is in `content_after_a_tall_block`.
#[derive(Clone, Copy, Debug)]
enum Content {
    /// A block of one line, 20 tall.
    Line,
    /// A stack of four lines, whose first line lies above its middle.
    Lines,
}

/// Where `content` lands in a wrapping row after a block as tall as each of `tall`, one frame each: shown directly or,
/// with `memo`, in a `MemoView`.
fn content_after_a_tall_block(content: Content, memo: bool, tall: &[f32]) -> Vec<Rect> {
    let mut frames = Frames::new();
    tall.iter()
        .map(|&tall| {
            let mut seen = Rect::NOTHING;
            frames.frame(vec![], |ui| {
                Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                    let _ = Block::new(Vec2::new(100.0, tall)).show(ui);
                    let show = |lines: &mut bool, ui: &mut Ui| {
                        if *lines {
                            Stack::new().show(ui, |ui, _| four_lines(&mut (), ui)).output.rect
                        } else {
                            Block::new(Vec2::new(100.0, 20.0)).show(ui).rect
                        }
                    };
                    let mut lines = matches!(content, Content::Lines);
                    seen =
                        if memo { MemoView::new("after a tall block", lines, show).show(ui).unwrap_or(Rect::NOTHING) } else { show(&mut lines, ui) };
                });
            });
            seen
        })
        .collect()
}

/// Regression: in a wrapping row a memoized block sat at the top of its line, while the same block shown directly takes
/// the line's height and sits at its middle. Content of more than one line sits at the line's top either way. A line
/// that becomes shorter moves the memoized block with it.
#[trial]
fn a_memoized_block_in_a_wrapping_row_sits_where_a_direct_one_does() {
    let tall = [100.0, 100.0, 100.0, 100.0, 60.0, 60.0];
    for content in [Content::Line, Content::Lines] {
        let direct = content_after_a_tall_block(content, false, &tall);
        let memoized = content_after_a_tall_block(content, true, &tall);
        for (frame, (direct, memoized)) in direct.iter().zip(&memoized).enumerate().skip(1) {
            assert!(direct.is_positive(), "{content:?} frame {frame}: the content is placed: {direct:?}");
            assert_eq!(memoized, direct, "{content:?} frame {frame}: the memoized content lands where the direct content does");
        }
    }
}

/// Where a tall block and a 20-tall block after it land in a wrapping row in `direction`, one frame for each height in
/// `tall`: the tall block shown directly or, with `memo_tall`, in a `MemoView`, and the block after it shown directly or,
/// with `memo_after`, in a `MemoView`. Each frame also gives the passes it took.
fn blocks_after_a_changing_sibling(direction: Direction, (memo_tall, memo_after): (bool, bool), tall: &[f32]) -> Vec<(Rect, Rect, usize)> {
    let mut frames = Frames::new();
    tall.iter()
        .map(|&tall| {
            let mut seen = (Rect::NOTHING, Rect::NOTHING);
            let passes = frames.frame(vec![], |ui| {
                with_env(
                    ui,
                    |o| o.direction = Some(direction),
                    |ui| {
                        Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                            let tall_block = |height: &mut u32, ui: &mut Ui| Block::new(Vec2::new(100.0, *height as f32)).show(ui).rect;
                            let mut height = tall as u32;
                            let tall = if memo_tall {
                                MemoView::new("changing sibling", height, tall_block).show(ui)
                            } else {
                                Some(tall_block(&mut height, ui))
                            };
                            let after = |_: &mut (), ui: &mut Ui| Block::new(Vec2::new(40.0, 20.0)).show(ui).rect;
                            let after =
                                if memo_after { MemoView::new("after a changing sibling", (), after).show(ui) } else { Some(after(&mut (), ui)) };
                            seen = (tall.unwrap_or(Rect::NOTHING), after.unwrap_or(Rect::NOTHING));
                        });
                    },
                );
            });
            (seen.0, seen.1, passes)
        })
        .collect()
}

/// Regression: in a wrapping row a memoized block that became shorter kept its line at its old height: its content took
/// that line's height, so the extent its run reported did not change and the row was not measured again, and the block
/// after it stayed at the middle of the old line. A line follows a memoized block that shrinks or grows as it follows the
/// same block shown directly, in both directions, whether the block after it is shown directly or memoized. A frame that
/// repeats the one before it takes no more passes than the direct blocks take.
#[trial]
fn a_line_follows_a_memoized_block_that_shrinks_or_grows() {
    let tall = [100.0, 100.0, 100.0, 60.0, 60.0, 60.0, 120.0, 120.0];
    let mut off = Vec::new();
    for direction in [Direction::Ltr, Direction::Rtl] {
        let direct = blocks_after_a_changing_sibling(direction, (false, false), &tall);
        for memo in [(true, false), (true, true), (false, true)] {
            let memoized = blocks_after_a_changing_sibling(direction, memo, &tall);
            for (frame, (direct, memoized)) in direct.iter().zip(&memoized).enumerate().skip(1) {
                assert!(direct.1.is_positive(), "{direction:?} frame {frame}: the block after the sibling is placed: {direct:?}");
                let repeats = tall[frame] == tall[frame - 1];
                if (memoized.0, memoized.1) != (direct.0, direct.1) || (repeats && memoized.2 > direct.2) {
                    off.push(format!("{direction:?} {memo:?} frame {frame}: memoized {memoized:?}, direct {direct:?}"));
                }
            }
        }
    }
    assert!(off.is_empty(), "the blocks land where the direct blocks do, in as many passes on a repeated frame:\n{}", off.join("\n"));
}

/// Direct children of a memoized view that wrap onto two lines inside its content do not take the height of the line
/// the view goes on: the first sits at the line's top at its own height, and the second follows it on the next line of
/// the content.
#[trial]
fn wrapped_children_of_a_memoized_view_keep_their_own_heights() {
    let mut frames = Frames::new();
    for frame in 0..6 {
        let mut seen = None;
        frames.frame(vec![], |ui| {
            in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 600.0)), |ui| {
                Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                    let _ = Block::new(Vec2::new(40.0, 100.0)).show(ui);
                    seen = MemoView::new("wrapped children", (), |_, ui| {
                        let first = Block::new(Vec2::new(180.0, 20.0)).show(ui).rect;
                        let second = Block::new(Vec2::new(180.0, 20.0)).show(ui).rect;
                        (first, second)
                    })
                    .show(ui);
                });
            });
        });
        if frame > 0 {
            let (first, second) = seen.expect("the wrapped children are visible");
            assert_eq!((first.top(), first.height()), (0.0, 20.0), "frame {frame}: the first child sits at the line's top: {first:?}");
            assert!(
                second.top() > first.top() && second.top() < first.bottom() + 10.0,
                "frame {frame}: the second child follows the first: {first:?} {second:?}"
            );
        }
    }
}

/// Children that wrap when props change sit at the line's top at their own heights in the changed frame and the
/// frame after it, where the same children in a wrapping row without a view sit.
#[trial]
fn children_that_start_wrapping_in_a_memoized_view_keep_their_own_heights() {
    let mut direct = Vec::new();
    for memo in [false, true] {
        let mut frames = Frames::new();
        for (frame, wraps) in [false, false, false, true, true].into_iter().enumerate() {
            let mut seen = None;
            let mut tall = Rect::NOTHING;
            frames.frame(vec![], |ui| {
                in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 600.0)), |ui| {
                    Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                        tall = Block::new(Vec2::new(40.0, 100.0)).show(ui).rect;
                        let content = |wraps: &mut bool, ui: &mut Ui| {
                            let first = Block::new(Vec2::new(180.0, 20.0)).show(ui).rect;
                            let second = wraps.then(|| Block::new(Vec2::new(180.0, 20.0)).show(ui).rect);
                            (first, second)
                        };
                        seen = if memo {
                            MemoView::new("children that wrap", wraps, content).show(ui)
                        } else {
                            Row::new().wrap(true).show(ui, |ui, _| content(&mut { wraps }, ui)).inner
                        };
                    });
                });
            });
            let (first, second) = seen.expect("the wrapped children are visible");
            if !memo {
                direct.push((first, second));
            }
            if wraps {
                let second = second.expect("the content shows a second child");
                assert_eq!(first.height(), 20.0, "memo {memo} frame {frame}: the first child keeps its height: {first:?}");
                assert_eq!(second.height(), first.height(), "memo {memo} frame {frame}: both children keep their own heights");
                assert!(
                    (first.top() - tall.top()).abs() <= SLACK,
                    "memo {memo} frame {frame}: the first child sits at the tall sibling's top: {first:?} {tall:?}"
                );
                assert!(
                    second.top() >= first.bottom() && second.top() < first.bottom() + 10.0,
                    "memo {memo} frame {frame}: the second child follows the first: {first:?} {second:?}"
                );
                if memo {
                    assert_eq!((first, Some(second)), direct[frame], "frame {frame}: the memoized children land where the direct children do");
                }
            }
        }
    }
}

/// A skipped view uses the current line height after its tall sibling shrinks above the viewport.
#[trial]
fn a_skipped_memoized_view_uses_the_current_wrapping_line_height() {
    use craft_ui::testing::{MemoRun, last_pass_memo_runs};

    let mut direct = Vec::<Rect>::new();
    for memo in [false, true] {
        let mut frames = Frames::new();
        for frame in 0..14 {
            let mut tall = Rect::NOTHING;
            let mut later = Rect::NOTHING;
            let mut viewport = Rect::NOTHING;
            let height = if frame < 10 { 100.0 } else { 40.0 };
            let events = match frame {
                4 => vec![pointer::moved(Pos2::new(150.0, 100.0))],
                5 => vec![pointer::wheel(-300.0)],
                _ => vec![],
            };
            frames.frame(events, |ui| {
                in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
                    Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                        viewport = cx.rect;
                        Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                            tall = Block::new(Vec2::new(40.0, height)).show(ui).rect;
                            let content = |_: &mut (), ui: &mut Ui| Block::new(Vec2::new(180.0, 20.0)).show(ui).rect;
                            if memo {
                                let _ = MemoView::new("short scrolled block", (), content).show(ui);
                            } else {
                                content(&mut (), ui);
                            }
                            later = Block::new(Vec2::new(280.0, 20.0)).show(ui).rect;
                        });
                        let _ = Block::new(Vec2::new(100.0, 1000.0)).show(ui);
                    });
                });
            });
            if memo {
                assert_eq!(later, direct[frame], "frame {frame}: the later line lands where the direct content places it");
            } else {
                direct.push(later);
            }
            assert!(
                later.top() >= tall.bottom() && later.top() < tall.bottom() + 10.0,
                "memo {memo} frame {frame}: the later line follows the current line: {tall:?} {later:?}"
            );
            if frame >= 9 {
                assert!(tall.bottom() < viewport.top(), "memo {memo} frame {frame}: the first line is above the viewport");
                if memo {
                    let runs = last_pass_memo_runs(&frames.ctx);
                    assert!(
                        !runs.is_empty() && runs.iter().all(|run| run.2 == MemoRun::OutOfView),
                        "frame {frame}: the short view is skipped: {runs:?}"
                    );
                }
            }
        }
    }
}

/// The passes of each frame that scrolls content on a taller wrapping line out of view and then idles: shown directly
/// or, with `memo`, in a `MemoView`; and whether the memoized content was skipped in the last pass of each frame.
/// The content receives whether it is memoized, so nested views can show their content directly for comparison.
fn passes_scrolling_content_away(memo: bool, content: fn(&mut bool, &mut Ui)) -> Vec<(usize, bool)> {
    use craft_ui::testing::{MemoRun, last_pass_memo_runs};

    let mut frames = Frames::new();
    (0..9)
        .map(|frame| {
            let events = match frame {
                4 => vec![pointer::moved(Pos2::new(150.0, 100.0))],
                5 => vec![pointer::wheel(-300.0)],
                _ => vec![],
            };
            let passes = frames.frame(events, |ui| {
                in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
                    Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
                        Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                            let _ = Block::new(Vec2::new(40.0, 100.0)).show(ui);
                            if memo {
                                let _ = MemoView::new("content scrolled away", memo, content).show(ui);
                            } else {
                                content(&mut false, ui);
                            }
                        });
                        let _ = Block::new(Vec2::new(100.0, 1000.0)).show(ui);
                    });
                });
            });
            let runs = last_pass_memo_runs(&frames.ctx);
            (passes, !runs.is_empty() && runs.iter().all(|run| run.2 == MemoRun::OutOfView))
        })
        .collect()
}

/// A short memoized block on a taller wrapping line reports the same extent to the layout memory whether it runs or is
/// skipped out of view: scrolling it away takes no more passes than scrolling the same block shown directly.
#[trial]
fn a_short_memoized_block_scrolled_off_a_taller_line_takes_no_extra_passes() {
    fn content(_: &mut bool, ui: &mut Ui) {
        let _ = Block::new(Vec2::new(180.0, 20.0)).show(ui);
    }

    let direct = passes_scrolling_content_away(false, content);
    let memoized = passes_scrolling_content_away(true, content);
    assert!(memoized[6..].iter().all(|(_, skipped)| *skipped), "the memoized block is skipped once scrolled away: {memoized:?}");
    for (frame, ((direct, _), (memoized, _))) in direct.iter().zip(&memoized).enumerate().skip(1) {
        assert!(memoized <= direct, "frame {frame}: the memoized block takes {memoized} passes, the direct block {direct}");
    }
}

/// A nested memoized block reports its own height through its parent when scrolling off a taller wrapping line.
#[trial]
fn a_nested_memoized_block_scrolled_off_a_taller_line_takes_no_extra_passes() {
    fn content(memo: &mut bool, ui: &mut Ui) {
        let block = |_: &mut (), ui: &mut Ui| Block::new(Vec2::new(180.0, 20.0)).show(ui).rect;
        if *memo {
            let _ = MemoView::new("nested block scrolled away", (), block).show(ui);
        } else {
            block(&mut (), ui);
        }
    }

    let direct = passes_scrolling_content_away(false, content);
    let memoized = passes_scrolling_content_away(true, content);
    assert!(memoized[6..].iter().all(|(_, skipped)| *skipped), "the nested content is skipped once scrolled away: {memoized:?}");
    for (frame, ((direct, _), (memoized, _))) in direct.iter().zip(&memoized).enumerate().skip(1) {
        assert!(memoized <= direct, "frame {frame}: the nested view takes {memoized} passes, the direct content {direct}");
    }
}

/// Direct egui allocations that wrap keep the preceding Craft block out of the outer line's alignment slot.
#[trial]
fn direct_allocations_that_wrap_in_a_memoized_view_keep_their_own_heights() {
    let mut direct = Vec::new();
    for memo in [false, true] {
        let mut frames = Frames::new();
        for frame in 0..6 {
            let mut seen = None;
            let mut tall = Rect::NOTHING;
            frames.frame(vec![], |ui| {
                in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 600.0)), |ui| {
                    Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                        tall = Block::new(Vec2::new(40.0, 100.0)).show(ui).rect;
                        let content = |_: &mut (), ui: &mut Ui| {
                            let first = Block::new(Vec2::new(180.0, 20.0)).show(ui).rect;
                            let second = ui.allocate_space(Vec2::new(180.0, 20.0)).1;
                            (first, second)
                        };
                        seen = if memo {
                            MemoView::new("direct allocation that wraps", (), content).show(ui)
                        } else {
                            Row::new().wrap(true).show(ui, |ui, _| content(&mut (), ui)).inner
                        };
                    });
                });
            });
            let (first, second) = seen.expect("the wrapped children are visible");
            if !memo {
                direct.push((first, second));
            }
            assert_eq!(first.height(), 20.0, "memo {memo} frame {frame}: the first child keeps its height");
            assert_eq!(second.height(), first.height(), "memo {memo} frame {frame}: both children keep their own heights");
            assert!((first.top() - tall.top()).abs() <= SLACK, "memo {memo} frame {frame}: the first child sits at the tall sibling's top");
            assert!(
                second.top() >= first.bottom() && second.top() < first.bottom() + 10.0,
                "memo {memo} frame {frame}: the direct allocation follows the first child: {first:?} {second:?}"
            );
            if memo {
                assert_eq!((first, second), direct[frame], "frame {frame}: the memoized children land where the direct children do");
            }
        }
    }
}

/// A direct egui allocation taller than the Craft block beside it, on the same line, is not taken for a wrap: the
/// memoized children land where the direct children do.
#[trial]
fn a_taller_direct_allocation_on_the_same_line_is_not_a_wrap() {
    let mut direct = Vec::new();
    for memo in [false, true] {
        let mut frames = Frames::new();
        for frame in 0..6 {
            let mut seen = None;
            frames.frame(vec![], |ui| {
                in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 600.0)), |ui| {
                    Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                        let _ = Block::new(Vec2::new(40.0, 100.0)).show(ui);
                        let content = |_: &mut (), ui: &mut Ui| {
                            let first = Block::new(Vec2::new(40.0, 20.0)).show(ui).rect;
                            let second = ui.allocate_space(Vec2::new(40.0, 80.0)).1;
                            (first, second)
                        };
                        seen = if memo {
                            MemoView::new("taller direct allocation", (), content).show(ui)
                        } else {
                            Row::new().wrap(true).show(ui, |ui, _| content(&mut (), ui)).inner
                        };
                    });
                });
            });
            let (first, second) = seen.expect("the children are visible");
            assert!((second.top() - first.top()).abs() <= SLACK, "memo {memo} frame {frame}: both children share a line: {first:?} {second:?}");
            if memo {
                assert_eq!((first, second), direct[frame], "frame {frame}: the memoized children land where the direct children do");
            } else {
                direct.push((first, second));
            }
        }
    }
}

/// A direct egui allocation taller than the Craft block beside it sets the wrapping line's height, and the line shrinks
/// when the allocation shrinks, with a memoized view as with direct children. Content taller than its tracked slots
/// keeps its own heights, so the block is not stretched to the line.
#[trial]
fn a_shrinking_direct_allocation_beside_a_block_shrinks_its_line() {
    let mut direct = Vec::new();
    for memo in [false, true] {
        let mut frames = Frames::new();
        for frame in 0..8 {
            let tall: f32 = if frame < 4 { 100.0 } else { 60.0 };
            let mut below = Rect::NOTHING;
            frames.frame(vec![], |ui| {
                in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 600.0)), |ui| {
                    Stack::new().show(ui, |ui, _| {
                        Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                            fn content(tall: &mut f32, ui: &mut Ui) {
                                let _ = Block::new(Vec2::new(40.0, 20.0)).show(ui);
                                let _ = ui.allocate_space(Vec2::new(40.0, *tall));
                            }
                            if memo {
                                let _ = MemoView::new("shrinking allocation", tall, content).show(ui);
                            } else {
                                Row::new().wrap(true).show(ui, |ui, _| content(&mut { tall }, ui));
                            }
                        });
                        below = Block::new(Vec2::new(40.0, 10.0)).show(ui).rect;
                    });
                });
            });
            if memo {
                assert_eq!(below, direct[frame], "frame {frame}: the line below sits where it does with direct children");
            } else {
                direct.push(below);
            }
        }
    }
}

/// A view that narrows to fit the rest of a wrapping line moves onto that line in the frame it narrows, where a direct
/// child goes, while a taller sibling makes the row measure again.
#[trial]
fn a_view_that_narrows_moves_onto_the_current_line_in_the_same_frame() {
    fn content(width: &mut f32, ui: &mut Ui) -> Rect {
        Block::new(Vec2::new(*width, 20.0)).show(ui).rect
    }

    let mut direct = Vec::new();
    for memo in [false, true] {
        let mut frames = Frames::new();
        for frame in 0..8 {
            let width: f32 = if frame < 4 { 150.0 } else { 50.0 };
            let sibling: f32 = if frame < 4 { 40.0 } else { 60.0 };
            let mut seen = None;
            frames.frame(vec![], |ui| {
                in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 600.0)), |ui| {
                    Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                        let _ = Block::new(Vec2::new(200.0, sibling)).show(ui);
                        seen = if memo {
                            MemoView::new("narrowing view", width, content).show(ui)
                        } else {
                            Row::new().wrap(true).show(ui, |ui, _| content(&mut { width }, ui)).inner
                        };
                    });
                });
            });
            let seen = seen.expect("the view is visible");
            if memo {
                assert_eq!(seen, direct[frame], "frame {frame}: the memoized block lands where the direct block does");
            } else {
                direct.push(seen);
            }
        }
    }
}

/// A view containing only a nested view passes its wrapping line's height to the nested block in every frame.
#[trial]
fn a_nested_memoized_block_in_a_wrapping_row_sits_where_a_direct_one_does() {
    fn content(_: &mut (), ui: &mut Ui) -> Rect {
        Block::new(Vec2::new(180.0, 20.0)).show(ui).rect
    }

    let mut direct = Vec::new();
    for memo in [false, true] {
        let mut frames = Frames::new();
        for frame in 0..6 {
            let mut seen = None;
            frames.frame(vec![], |ui| {
                in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 600.0)), |ui| {
                    Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                        let _ = Block::new(Vec2::new(40.0, 100.0)).show(ui);
                        seen = if memo {
                            MemoView::new("outer wrapping view", (), |_, ui| {
                                MemoView::new("nested wrapping block", (), content).show(ui).expect("the nested block is visible")
                            })
                            .show(ui)
                        } else {
                            Some(content(&mut (), ui))
                        };
                    });
                });
            });
            let seen = seen.expect("the block is visible");
            assert!(seen.is_positive(), "memo {memo} frame {frame}: the block is placed: {seen:?}");
            if memo {
                assert_eq!(seen, direct[frame], "frame {frame}: the nested memoized block lands where the direct block does");
            } else {
                direct.push(seen);
            }
        }
    }
}

/// An egui allocation that wraps after a nested view follows the block at its own height.
#[trial]
fn an_allocation_that_wraps_after_a_nested_memoized_block_keeps_its_own_height() {
    fn content(nested: &mut bool, ui: &mut Ui) -> (Rect, Rect) {
        let block = |_: &mut (), ui: &mut Ui| Block::new(Vec2::new(180.0, 20.0)).show(ui).rect;
        let first = if *nested {
            MemoView::new("nested block before wrapping allocation", (), block).show(ui).expect("the nested block is visible")
        } else {
            block(&mut (), ui)
        };
        let second = ui.allocate_space(Vec2::new(180.0, 20.0)).1;
        (first, second)
    }

    let mut direct = Vec::new();
    for memo in [false, true] {
        let mut frames = Frames::new();
        for frame in 0..6 {
            let mut seen = None;
            let mut tall = Rect::NOTHING;
            frames.frame(vec![], |ui| {
                in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 600.0)), |ui| {
                    Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                        tall = Block::new(Vec2::new(40.0, 100.0)).show(ui).rect;
                        seen = if memo {
                            MemoView::new("outer view with wrapping allocation", true, content).show(ui)
                        } else {
                            Row::new().wrap(true).show(ui, |ui, _| content(&mut false, ui)).inner
                        };
                    });
                });
            });
            let (first, second) = seen.expect("the block and allocation are visible");
            if !memo {
                direct.push((first, second));
            }
            if frame > 0 {
                assert_eq!(first.height(), 20.0, "memo {memo} frame {frame}: the nested block keeps its height");
                assert_eq!(second.height(), first.height(), "memo {memo} frame {frame}: the allocation keeps its own height");
                assert!((first.top() - tall.top()).abs() <= SLACK, "memo {memo} frame {frame}: the nested block sits at the line's top");
                assert!(
                    second.top() >= first.bottom() && second.top() < first.bottom() + 10.0,
                    "memo {memo} frame {frame}: the allocation follows the nested block: {first:?} {second:?}"
                );
                if memo {
                    assert_eq!((first, second), direct[frame], "frame {frame}: the nested block and allocation land where the direct content does");
                }
            }
        }
    }
}

/// Where a memoized line keyed `key` and the block 400 tall beside it land in a grid cell under a block 150 tall, in a
/// body that scrolls in a view 300 by 200 at the origin, with a block below the grid to scroll past it, in a frame
/// carrying `events`; `None` for a line out of view.
fn scrolled_cell(frames: &mut Frames, key: &str, events: Vec<egui::Event>) -> (Option<Rect>, Rect, Rect) {
    scrolled_cell_under(frames, key, 150.0, events)
}

/// The memoized line, its row and the viewport under a block `height` tall, with only the line eligible to anchor.
fn scrolled_cell_under(frames: &mut Frames, key: &str, height: f32, events: Vec<egui::Event>) -> (Option<Rect>, Rect, Rect) {
    let mut seen = (None, Rect::NOTHING, Rect::NOTHING);
    frames.frame(events, |ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
            Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                seen.2 = cx.rect;
                let _ = Block::new(Vec2::new(100.0, height)).show(ui);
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

/// A visible memoized cell anchors the scroll view by its row's top when content above the grid grows, with that top
/// above the viewport and no other child eligible to anchor: the row stays where it was in the view.
#[trial]
fn a_visible_memoized_cell_keeps_its_place_when_content_above_its_centered_row_grows() {
    let mut frames = Frames::new();
    for _ in 0..4 {
        scrolled_cell_under(&mut frames, "anchor", 150.0, vec![]);
    }
    let view = scrolled_cell_under(&mut frames, "anchor", 150.0, vec![]).2;
    scrolled_cell_under(&mut frames, "anchor", 150.0, vec![pointer::moved(view.center())]);
    scrolled_cell_under(&mut frames, "anchor", 150.0, vec![pointer::wheel(-200.0)]);
    let mut seen = (None, Rect::NOTHING, Rect::NOTHING);
    for _ in 0..4 {
        seen = scrolled_cell_under(&mut frames, "anchor", 150.0, vec![]);
    }
    let (cell, row, view) = seen;
    let cell = cell.expect("the visible cell runs or replays");
    assert!(row.top() < view.top() && view.contains_rect(cell), "the row starts above the view and the cell inside it: {row:?} {cell:?} {view:?}");
    for frame in 0..4 {
        let (_, grown, _) = scrolled_cell_under(&mut frames, "anchor", 230.0, vec![]);
        assert!((grown.top() - row.top()).abs() <= SLACK, "frame {frame}: the row stays where it was in the view: {row:?} {grown:?}");
    }
}

/// A block 100 wide and `height` tall, shown directly or as a memoized view's content.
fn block_tall(height: &mut u32, ui: &mut Ui) -> Rect {
    Block::new(Vec2::new(100.0, *height as f32)).show(ui).rect
}

/// Where a block `height` tall lands in a centered grid cell beside a block 800 tall, in a body that scrolls in a view
/// 300 by 200 at the origin, shown directly or, with `memo`, in a memoized view, and the view's rect; `None` for a
/// memoized view out of view.
fn growing_cell(frames: &mut Frames, memo: bool, height: u32) -> (Option<Rect>, Rect) {
    let mut seen = (None, Rect::NOTHING);
    frames.frame(vec![], |ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
            Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                seen.1 = cx.rect;
                Grid::new(&HALVES).fill().show(ui, |ui, _| {
                    let mut height = height;
                    seen.0 = if memo { MemoView::new("grow", height, block_tall).show(ui) } else { Some(block_tall(&mut height, ui)) };
                    let _ = Block::new(Vec2::new(100.0, 800.0)).show(ui);
                });
            });
        });
    });
    seen
}

/// A `MemoView` in a visible centered row takes part even when its short content is below the view. Growing content
/// reaches into the view at the row's middle in the first changed frame and later frames.
#[trial]
fn a_memoized_view_out_of_view_in_a_centered_cell_runs_when_new_props_reach_into_view() {
    let mut frames = Frames::new();
    for _ in 0..4 {
        growing_cell(&mut frames, false, 600);
    }
    let (direct, view) = growing_cell(&mut frames, false, 600);
    let direct = direct.expect("the direct block is placed");
    assert!(direct.intersects(view), "the direct block reaches into the view: {direct:?} {view:?}");
    for _ in 0..8 {
        growing_cell(&mut frames, true, 20);
    }
    let runs = craft_ui::testing::last_pass_memo_runs(&frames.ctx);
    assert!(!runs.is_empty(), "the short view takes part in the last pass");
    assert!(runs.iter().all(|run| run.2 != craft_ui::testing::MemoRun::OutOfView), "the short view's visible row runs or replays: {runs:?}");
    for frame in 0..4 {
        let (memoized, _) = growing_cell(&mut frames, true, 600);
        let memoized = memoized.expect("the memoized block that reaches into the view runs");
        assert!(
            (memoized.top() - direct.top()).abs() <= SLACK && (memoized.bottom() - direct.bottom()).abs() <= SLACK,
            "frame {frame}: the memoized block {memoized:?} lands where the direct one {direct:?} does"
        );
    }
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

/// A memoized block beyond the viewport stays culled when a horizontally scrolling wrapping row has no finite line
/// width, including when its props change.
#[trial]
fn a_memoized_block_beyond_a_horizontally_scrolling_wrapping_row_stays_culled() {
    use craft_ui::testing::{MemoRun, last_pass_memo_runs};

    let mut frames = Frames::new();
    for revision in 0..5 {
        let warm = revision == 0;
        let mut seen = (None, Rect::NOTHING);
        frames.idle(4, |ui| {
            in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
                Stack::new().fill().scroll(Scroll::horizontal()).show(ui, |ui, cx| {
                    seen.1 = cx.rect;
                    Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                        let _ = Block::new(Vec2::new(900.0, 20.0)).show(ui);
                        let view = MemoView::new("distant block", 100 + revision, block_of);
                        seen.0 = if warm { view.shown_out_of_view().show(ui) } else { view.show(ui) };
                    });
                });
            });
        });
        if warm {
            let block = seen.0.expect("the warm run places the distant block");
            assert!(block.left() > seen.1.right(), "the block lies beyond the viewport: {block:?} {:?}", seen.1);
        } else {
            assert!(seen.0.is_none(), "revision {revision}: the distant block stays culled: {seen:?}");
            let runs = last_pass_memo_runs(&frames.ctx);
            assert!(
                !runs.is_empty() && runs.iter().all(|run| run.2 == MemoRun::OutOfView),
                "revision {revision}: the distant view stays culled: {runs:?}"
            );
        }
    }
}

/// A memoized block stays culled when its current-line placement is right of the viewport and its next-line
/// placement is below it, including when its props change.
#[trial]
fn a_memoized_block_stays_culled_between_offscreen_wrap_positions() {
    use craft_ui::testing::{MemoRun, last_pass_memo_runs};

    let mut frames = Frames::new();
    for revision in 0..5 {
        let warm = revision == 0;
        let mut seen = (None, Rect::NOTHING, Rect::NOTHING);
        frames.idle(4, |ui| {
            in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
                Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                    seen.2 = cx.rect;
                    Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                        seen.1 = Block::new(Vec2::new(900.0, 300.0)).show(ui).rect;
                        let view = MemoView::new("block between lines", 100 + revision, block_of);
                        seen.0 = if warm { view.shown_out_of_view().show(ui) } else { view.show(ui) };
                    });
                });
            });
        });
        assert!(seen.1.right() > seen.2.right(), "the current line's cursor is right of the viewport: {seen:?}");
        assert!(seen.1.bottom() > seen.2.bottom(), "the next line starts below the viewport: {seen:?}");
        if warm {
            let block = seen.0.expect("the warm run places the block");
            assert!(block.top() > seen.2.bottom(), "the block wraps below the viewport: {seen:?}");
        } else {
            assert!(seen.0.is_none(), "revision {revision}: the block stays culled: {seen:?}");
            let runs = last_pass_memo_runs(&frames.ctx);
            assert!(
                !runs.is_empty() && runs.iter().all(|run| run.2 == MemoRun::OutOfView),
                "revision {revision}: neither wrap position meets the viewport: {runs:?}"
            );
        }
    }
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

/// A block that uses its available width, up to a limit wider than the paragraph line length.
fn width_sensitive_block(_: &mut (), ui: &mut Ui) -> Rect {
    let limit = WrapWidth::Dialog.points(Env::of(ui).tokens.tokens()) * 1.25;
    Block::new(Vec2::new(ui.available_width().min(limit), 20.0)).show(ui).rect
}

/// The width-sensitive child and the paragraph line length in a wrapping row aligned within a content-sized stack.
fn aligned_block_at_a_line_length(memo: bool, align: RowAlign) -> (Rect, f32) {
    let mut seen = (Rect::NOTHING, 0.0);
    Frames::new().idle(4, |ui| {
        Row::new().show(ui, |ui, _| {
            Stack::new().least_width(LeastWidth::WideDialog).wrap_width(WrapWidth::Dialog).show(ui, |ui, _| {
                seen.1 = WrapWidth::Dialog.points(Env::of(ui).tokens.tokens());
                Row::new().wrap(true).fill_width().align(align).show(ui, |ui, _| {
                    seen.0 = if memo {
                        MemoView::new("width-sensitive block", (), width_sensitive_block).show(ui).unwrap_or(Rect::NOTHING)
                    } else {
                        width_sensitive_block(&mut (), ui)
                    };
                });
            });
        });
    });
    seen
}

/// Center and End rows offer a memoized child the same measuring width as a direct child when a paragraph limit
/// applies to the surrounding stack. Both children can take more than the paragraph line length.
#[trial]
fn a_memoized_child_of_an_aligned_wrapping_row_keeps_the_offered_width() {
    for align in [RowAlign::Center, RowAlign::End] {
        let (direct, measure) = aligned_block_at_a_line_length(false, align);
        assert!(direct.is_positive() && direct.width() > measure, "{align:?}: the direct child exceeds the paragraph limit: {direct:?} {measure}");
        let (memoized, _) = aligned_block_at_a_line_length(true, align);
        assert_eq!(memoized, direct, "{align:?}: the memoized child gets the direct child's room and placement");
    }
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CenteringContent {
    Block,
    Multiline,
    Mixed,
    Nested,
}

fn scrolled_gridless_centering(
    frames: &mut Frames,
    choices: (bool, CenteringContent, bool, f32),
    events: Vec<egui::Event>,
) -> (Option<Rect>, Rect, Rect) {
    scrolled_gridless_centering_clipped(frames, choices, None, events)
}

fn scrolled_gridless_centering_clipped(
    frames: &mut Frames,
    (wrap, content, warm, height): (bool, CenteringContent, bool, f32),
    clip_right: Option<f32>,
    events: Vec<egui::Event>,
) -> (Option<Rect>, Rect, Rect) {
    fn contents(content: &mut u32, ui: &mut Ui) -> Rect {
        if *content == CenteringContent::Block as u32 {
            return Block::new(Vec2::new(100.0, 20.0)).show(ui).rect;
        }
        if *content == CenteringContent::Nested as u32 {
            return MemoView::new("nested centered control", 100, block_of).show(ui).unwrap_or(Rect::NOTHING);
        }
        let multiline = Stack::new()
            .show(ui, |ui, _| {
                Text::new("Upper line").show(ui);
                Text::new("Lower line").show(ui);
            })
            .output
            .rect;
        if *content == CenteringContent::Mixed as u32 { Block::new(Vec2::new(100.0, 20.0)).show(ui).rect } else { multiline }
    }

    let mut seen = (None, Rect::NOTHING, Rect::NOTHING);
    frames.frame(events, |ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
            if let Some(right) = clip_right {
                let mut clip = ui.clip_rect();
                clip.max.x = clip.max.x.min(right);
                ui.set_clip_rect(clip);
            }
            Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                seen.2 = cx.rect;
                Row::new().wrap(wrap).fill_width().show(ui, |ui, _| {
                    // Give the unmeasured nested view a first position inside the viewport.
                    let lead_width = if content == CenteringContent::Nested && warm { 100.0 } else { 300.0 };
                    Block::new(Vec2::new(lead_width, 20.0)).show(ui);
                    let view = MemoView::new("child that can move to a wrapping line", content as u32, contents);
                    seen.0 = if warm { view.shown_out_of_view().show(ui) } else { view.show(ui) };
                    seen.1 = Block::new(Vec2::new(100.0, height)).show(ui).rect;
                });
                Block::new(Vec2::new(100.0, 1000.0)).show(ui);
            });
        });
    });
    seen
}

#[trial]
fn a_naturally_measured_memoized_child_centers_into_view_on_its_first_wrapped_line() {
    let mut frames = Frames::new();
    let short = (false, CenteringContent::Block, true, 20.0);
    for _ in 0..4 {
        scrolled_gridless_centering(&mut frames, short, vec![]);
    }
    let view = scrolled_gridless_centering(&mut frames, short, vec![]).2;
    scrolled_gridless_centering(&mut frames, short, vec![pointer::moved(view.center())]);
    scrolled_gridless_centering(&mut frames, (false, CenteringContent::Block, false, 20.0), vec![pointer::wheel(-200.0)]);
    for _ in 0..3 {
        scrolled_gridless_centering(&mut frames, (false, CenteringContent::Block, false, 20.0), vec![]);
    }
    let (child, row, view) = scrolled_gridless_centering(&mut frames, (true, CenteringContent::Block, false, 400.0), vec![]);
    assert!(row.top() < view.top() && view.contains(row.center()), "{row:?} in {view:?}");
    let child = child.expect("the previously natural child appears on its first centered line");
    assert!(child.intersects(view) && (child.center().y - row.center().y).abs() <= SLACK, "{child:?} and {row:?}");
}

#[trial]
fn a_mixed_or_nested_memoized_view_shows_its_centered_control() {
    for content in [CenteringContent::Mixed, CenteringContent::Nested] {
        let mut frames = Frames::new();
        let short = (true, content, true, 72.0);
        for _ in 0..4 {
            scrolled_gridless_centering(&mut frames, short, vec![]);
        }
        let (control, _, view) = scrolled_gridless_centering(&mut frames, short, vec![]);
        assert!(control.is_some_and(|control| control.intersect(view).is_positive()), "{content:?} is visible before scrolling");
        scrolled_gridless_centering(&mut frames, short, vec![pointer::moved(view.center())]);
        let culled = (true, content, false, 72.0);
        scrolled_gridless_centering(&mut frames, culled, vec![pointer::wheel(-200.0)]);
        for _ in 0..3 {
            scrolled_gridless_centering(&mut frames, culled, vec![]);
        }
        let tall = (true, content, false, 400.0);
        let (control, row, view) = scrolled_gridless_centering(&mut frames, tall, vec![]);
        assert!(row.top() + 56.0 < view.top() && view.contains(row.center()), "{row:?} in {view:?}");
        let control = control.expect("the centered control is visible");
        assert!(control.intersects(view) && (control.center().y - row.center().y).abs() <= SLACK, "{control:?} and {row:?}");
    }
}

#[trial]
fn a_memoized_view_stays_culled_when_its_centered_control_is_outside_the_horizontal_clip() {
    let mut frames = Frames::new();
    let warm = (true, CenteringContent::Mixed, true, 72.0);
    for _ in 0..4 {
        scrolled_gridless_centering(&mut frames, warm, vec![]);
    }
    let (control, _, view) = scrolled_gridless_centering(&mut frames, warm, vec![]);
    let control = control.expect("the control is measured before scrolling");
    let clip_right = 45.0;
    assert!(control.left() > clip_right, "the horizontal clip excludes the centered control: {control:?}");
    scrolled_gridless_centering(&mut frames, warm, vec![pointer::moved(view.center())]);
    let short = (true, CenteringContent::Mixed, false, 72.0);
    scrolled_gridless_centering(&mut frames, short, vec![pointer::wheel(-200.0)]);
    for _ in 0..3 {
        scrolled_gridless_centering(&mut frames, short, vec![]);
    }
    let tall = (true, CenteringContent::Mixed, false, 400.0);
    let (control, row, view) = scrolled_gridless_centering_clipped(&mut frames, tall, Some(clip_right), vec![]);
    assert!(row.top() + 56.0 < view.top() && view.y_range().contains(row.center().y));
    assert!(control.is_none(), "the empty space left of the centered control does not wake the memoized view: {control:?}");
}

#[trial]
fn a_top_aligned_memoized_multiline_child_stays_culled_when_only_the_lines_middle_is_visible() {
    let mut frames = Frames::new();
    let short = (true, CenteringContent::Multiline, true, 72.0);
    for _ in 0..4 {
        scrolled_gridless_centering(&mut frames, short, vec![]);
    }
    let view = scrolled_gridless_centering(&mut frames, short, vec![]).2;
    scrolled_gridless_centering(&mut frames, short, vec![pointer::moved(view.center())]);
    scrolled_gridless_centering(&mut frames, (true, CenteringContent::Multiline, false, 72.0), vec![pointer::wheel(-200.0)]);
    for _ in 0..3 {
        scrolled_gridless_centering(&mut frames, (true, CenteringContent::Multiline, false, 72.0), vec![]);
    }
    let (child, row, view) = scrolled_gridless_centering(&mut frames, (true, CenteringContent::Multiline, false, 400.0), vec![]);
    assert!(row.top() + 60.0 < view.top() && view.contains(row.center()), "{row:?} in {view:?}");
    assert!(child.is_none(), "multiline content stays above the visible portion: {child:?}");
}

fn scrolled_wrapping_line(
    frames: &mut Frames,
    (width, height, memo): (u32, f32, bool),
    warm: bool,
    events: Vec<egui::Event>,
) -> (Option<Rect>, Rect, Rect) {
    let mut seen = (None, Rect::NOTHING, Rect::NOTHING);
    frames.frame(events, |ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
            Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                seen.2 = cx.rect;
                Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                    let _ = Block::new(Vec2::new(300.0, 20.0)).show(ui);
                    seen.0 = if memo {
                        let view = MemoView::new("short block on second line", width, block_of);
                        if warm { view.shown_out_of_view().show(ui) } else { view.show(ui) }
                    } else {
                        Some(Block::new(Vec2::new(width as f32, 20.0)).show(ui).rect)
                    };
                    seen.1 = Block::new(Vec2::new(100.0, height)).show(ui).rect;
                });
                let _ = Block::new(Vec2::new(100.0, 1000.0)).show(ui);
            });
        });
    });
    seen
}

fn hide_the_short_wrapping_line(frames: &mut Frames, memo: bool) {
    let short = (100, 20.0, memo);
    for _ in 0..4 {
        scrolled_wrapping_line(frames, short, true, vec![]);
    }
    let view = scrolled_wrapping_line(frames, short, false, vec![]).2;
    scrolled_wrapping_line(frames, short, false, vec![pointer::moved(view.center())]);
    scrolled_wrapping_line(frames, short, false, vec![pointer::wheel(-200.0)]);
    let mut seen = (None, Rect::NOTHING, Rect::NOTHING);
    for _ in 0..3 {
        seen = scrolled_wrapping_line(frames, short, false, vec![]);
    }
    assert!(seen.1.bottom() < seen.2.top(), "the short line is above the viewport: {seen:?}");
    if memo {
        assert!(seen.0.is_none(), "the short child is out of view: {seen:?}");
    }
}

/// A short memoized child runs when a taller sibling centers it in view while its line's top stays above the viewport.
#[trial]
fn a_memoized_child_runs_when_its_wrapped_lines_height_reaches_into_view() {
    let mut frames = Frames::new();
    hide_the_short_wrapping_line(&mut frames, true);
    for frame in 0..3 {
        let (child, tall, view) = scrolled_wrapping_line(&mut frames, (100, 400.0, true), false, vec![]);
        assert!(tall.top() < view.top() && view.contains(tall.center()), "frame {frame}: the line's middle is visible: {tall:?} {view:?}");
        let child = child.expect("the child centered in view runs or replays");
        assert!(child.intersects(view), "frame {frame}: the child reaches into view: {child:?} {view:?}");
        assert!((child.center().y - tall.center().y).abs() <= SLACK, "frame {frame}: the child is centered on its line: {child:?} {tall:?}");
    }
}

#[trial]
fn a_memoized_child_widening_as_it_returns_to_view_reflows_its_wrapping_row_on_repaint() {
    let sibling = |width, memo| {
        let mut frames = Frames::new();
        hide_the_short_wrapping_line(&mut frames, memo);
        // The widening is measured on the replacement pass or on the next repaint.
        scrolled_wrapping_line(&mut frames, (width, 400.0, memo), false, vec![]);
        scrolled_wrapping_line(&mut frames, (width, 400.0, memo), false, vec![]).1
    };
    let narrow = sibling(100, false);
    let wide = sibling(240, false);
    assert!(wide.top() > narrow.top() + SLACK, "the wide direct child wraps its sibling onto a new line");
    let memoized = sibling(240, true);
    assert!((memoized.top() - wide.top()).abs() <= SLACK, "the sibling follows the wider child: {memoized:?} {wide:?}");
}

/// The memoized block `height` tall, its taller sibling and the viewport in a wrapping row under `scroll`.
/// `warm` places the block even outside the viewport, to establish its extent before it grows.
fn growing_wrapping_block(frames: &mut Frames, scroll: Scroll, height: u32, warm: bool, events: Vec<egui::Event>) -> (Option<Rect>, Rect, Rect) {
    let mut seen = (None, Rect::NOTHING, Rect::NOTHING);
    frames.frame(events, |ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
            Stack::new().fill().scroll(scroll).show(ui, |ui, cx| {
                seen.2 = cx.rect;
                Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                    seen.1 = Block::new(Vec2::new(100.0, 1000.0)).show(ui).rect;
                    let view = MemoView::new("growing block", height, block_tall);
                    seen.0 = if warm { view.shown_out_of_view().show(ui) } else { view.show(ui) };
                });
                let _ = Block::new(Vec2::new(100.0, 1000.0)).show(ui);
            });
        });
    });
    seen
}

/// A memoized block above the viewport runs when its props make it taller on a line whose taller sibling is visible,
/// with the next line below the viewport, and its run reaches into the viewport.
#[trial]
fn a_memoized_block_above_the_view_runs_when_it_grows_on_a_visible_wrapping_line() {
    growing_block_on_a_visible_line(Scroll::vertical());
}

/// A memoized block above the viewport runs when it grows into the visible part of its line in a body that scrolls
/// along both axes, even though the row has no finite wrapping width.
#[trial]
fn a_memoized_block_above_the_view_runs_when_it_grows_on_a_horizontally_scrolling_wrapping_line() {
    growing_block_on_a_visible_line(Scroll::both());
}

/// Checks that a short memoized block above the viewport runs when it grows into its visible line under `scroll`.
fn growing_block_on_a_visible_line(scroll: Scroll) {
    use craft_ui::testing::{MemoRun, last_pass_memo_runs};

    let mut frames = Frames::new();
    for _ in 0..4 {
        growing_wrapping_block(&mut frames, scroll, 20, true, vec![]);
    }
    let view = growing_wrapping_block(&mut frames, scroll, 20, true, vec![]).2;
    growing_wrapping_block(&mut frames, scroll, 20, true, vec![pointer::moved(view.center())]);
    growing_wrapping_block(&mut frames, scroll, 20, true, vec![pointer::wheel(-700.0)]);
    let mut short = (None, Rect::NOTHING, Rect::NOTHING);
    for _ in 0..4 {
        short = growing_wrapping_block(&mut frames, scroll, 20, true, vec![]);
    }
    let (block, tall, view) = short;
    let block = block.expect("the short block is placed before growing");
    assert!(block.bottom() < view.top(), "the short block is above the viewport: {block:?} {view:?}");
    assert!(tall.intersects(view) && tall.bottom() > view.bottom(), "the tall sibling is visible and the next line below: {tall:?} {view:?}");
    assert!(block.y_range().intersects(tall.y_range()), "the blocks share the first line: {block:?} {tall:?}");
    let (grown, _, view) = growing_wrapping_block(&mut frames, scroll, 900, false, vec![]);
    let runs = last_pass_memo_runs(&frames.ctx);
    assert!(runs.iter().any(|run| run.2 == MemoRun::Ran), "the grown view runs: {runs:?}");
    let grown = grown.expect("the grown view returns its run's value");
    assert!(grown.height() == 900.0 && grown.intersects(view), "the grown block reaches into the viewport: {grown:?} {view:?}");
}

/// The changing block, its preceding sibling, the viewport and the paragraph line length in a row inside a
/// content-sized stack. `wide` makes the block wrap; `warm` establishes its extent outside the viewport.
fn block_at_a_line_length(frames: &mut Frames, memo: bool, wide: bool, warm: bool, events: Vec<egui::Event>) -> (Option<Rect>, Rect, Rect, f32) {
    let mut seen = (None, Rect::NOTHING, Rect::NOTHING, 0.0);
    frames.frame(events, |ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
            Stack::new().fill().scroll(Scroll::both()).show(ui, |ui, cx| {
                seen.2 = cx.rect;
                seen.3 = WrapWidth::Dialog.points(Env::of(ui).tokens.tokens());
                let width = if wide { (seen.3 * 0.8) as u32 } else { 20 };
                let _ = Block::new(Vec2::new(100.0, 450.0)).show(ui);
                Row::new().show(ui, |ui, _| {
                    Stack::new().wrap_width(WrapWidth::Dialog).show(ui, |ui, _| {
                        Row::new().wrap(true).show(ui, |ui, _| {
                            seen.1 = Block::new(Vec2::new(seen.3 * 0.6, 100.0)).show(ui).rect;
                            seen.0 = if memo {
                                let view = MemoView::new("changing block", width, block_of);
                                if warm { view.shown_out_of_view().show(ui) } else { view.show(ui) }
                            } else {
                                Some(block_of(&mut { width }, ui))
                            };
                        });
                    });
                });
                let _ = Block::new(Vec2::new(seen.3 * 3.0, 1000.0)).show(ui);
            });
        });
    });
    seen
}

/// A measured child that widens onto a paragraph's next line runs when only its wider next-line placement meets a
/// viewport panned along both axes. Its real run lands where the direct child does in the changed frame.
#[trial]
fn a_widened_memoized_block_runs_on_the_next_line_of_a_row_that_wraps_at_a_line_length() {
    use craft_ui::testing::{MemoRun, last_pass_memo_runs};

    let mut probe = Frames::new();
    for _ in 0..4 {
        block_at_a_line_length(&mut probe, false, true, false, vec![]);
    }
    let (block, first, view, line_width) = block_at_a_line_length(&mut probe, false, true, false, vec![]);
    let block = block.expect("the direct wide block is placed");
    assert!(block.top() > first.bottom() && block.left() == first.left(), "the wide direct child wraps: {block:?} {first:?}");
    let gap = block.top() - first.bottom();
    let pan = Vec2::new(line_width * 0.55, block.top() + 5.0 - view.top());
    let mut direct = Rect::NOTHING;
    for memo in [false, true] {
        let mut frames = Frames::new();
        for _ in 0..4 {
            block_at_a_line_length(&mut frames, memo, false, true, vec![]);
        }
        let (short, first, view, _) = block_at_a_line_length(&mut frames, memo, false, true, vec![]);
        let short = short.expect("the narrow child is measured before scrolling");
        assert!(short.y_range().intersects(first.y_range()), "the narrow child fits the first line: {short:?} {first:?}");
        block_at_a_line_length(&mut frames, memo, false, true, vec![pointer::moved(view.center())]);
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: -pan,
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        };
        block_at_a_line_length(&mut frames, memo, false, true, vec![wheel]);
        for _ in 0..4 {
            block_at_a_line_length(&mut frames, memo, false, true, vec![]);
        }
        let (short, first, view, _) = block_at_a_line_length(&mut frames, memo, false, true, vec![]);
        let short = short.expect("the warm run keeps the narrow extent");
        let old_next = Rect::from_min_size(Pos2::new(first.left(), first.bottom() + gap), short.size());
        assert!(first.bottom() + gap < view.top(), "the current line and next-line top are above the viewport: {first:?} {view:?}");
        assert!(old_next.right() < view.left(), "the old next-line width cannot reach the viewport: {old_next:?} {view:?}");
        let (changed, _, view, _) = block_at_a_line_length(&mut frames, memo, true, false, vec![]);
        if memo {
            let runs = last_pass_memo_runs(&frames.ctx);
            assert!(runs.iter().any(|run| run.2 == MemoRun::Ran), "the changed frame runs the memoized child: {runs:?}");
        }
        let changed = changed.expect("the widened child is placed in the changed frame");
        assert!(changed.intersects(view) && changed.top() < view.top(), "the wider second line is partly visible: {changed:?} {view:?}");
        if memo {
            assert_eq!(changed, direct, "the real memoized run matches the direct child in the changed frame");
        } else {
            direct = changed;
        }
    }
}

/// The second block, its oversized preceding sibling and the viewport in a vertically scrolling wrapping row, with
/// the second block shown directly or, with `memo`, in a new memoized view.
fn new_scrolled_wrapping_block(frames: &mut Frames, memo: bool, events: Vec<egui::Event>) -> (Option<Rect>, Rect, Rect) {
    let mut seen = (None, Rect::NOTHING, Rect::NOTHING);
    frames.frame(events, |ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
            Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                seen.2 = cx.rect;
                let _ = Block::new(Vec2::new(100.0, 450.0)).show(ui);
                Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                    seen.1 = Block::new(Vec2::new(400.0, 100.0)).show(ui).rect;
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
    assert!(first.right() > view.right(), "the cursor after the first block is right of the viewport: {first:?} {view:?}");
    assert!(block.top() > first.bottom() && view.contains_rect(block), "the direct block wraps into the viewport: {block:?} {first:?} {view:?}");
    for frame in 0..4 {
        let (memoized, _, _) = new_scrolled_wrapping_block(&mut frames, true, vec![]);
        let memoized = memoized.expect("the new memoized block on the visible second line runs");
        assert_eq!(memoized, block, "frame {frame}: the memoized block lands where the direct block does");
    }
}

/// Shows many measured rows, reporting which memoized cells are shown in any run of the frame, sizing runs included,
/// where the view and rows lie, and which memoized cells are shown in the frame's last run.
fn many_scrolled_cells(frames: &mut Frames, revision: u32, events: Vec<egui::Event>) -> (Vec<bool>, Vec<Rect>, Rect, Vec<bool>) {
    let mut seen = (vec![false; 60], vec![Rect::NOTHING; 60], Rect::NOTHING, vec![false; 60]);
    frames.frame(events, |ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
            Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                seen.2 = cx.rect;
                Grid::new(&HALVES).fill().show(ui, |ui, _| {
                    for row in 0..60 {
                        seen.3[row] = MemoView::new(row, revision, |_, ui| line(&mut (), ui)).show(ui).is_some();
                        seen.0[row] |= seen.3[row];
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
        many_scrolled_cells(&mut frames, 0, vec![]);
    }
    let view = many_scrolled_cells(&mut frames, 0, vec![]).2;
    many_scrolled_cells(&mut frames, 0, vec![pointer::moved(view.center())]);
    many_scrolled_cells(&mut frames, 0, vec![pointer::wheel(-1000.0)]);
    let mut seen = (Vec::new(), Vec::new(), Rect::NOTHING, Vec::new());
    for revision in 1..=4 {
        seen = many_scrolled_cells(&mut frames, revision, vec![]);
        assert!(!seen.0[0] && !seen.0[59], "revision {revision}: cells far outside the view do not run: {:?}", seen.0);
    }
    assert!(seen.1[0].bottom() < seen.2.top() && seen.1[59].top() > seen.2.bottom(), "end rows are outside the view");
    assert!(!seen.0[0] && !seen.0[59], "cells far outside the view do not run: {:?}", seen.0);
    assert!(seen.3.iter().any(|shown| *shown), "cells in view still run in the last run");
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

/// The overflowing content, a block spanning its fixed column and the viewport after horizontal scrolling.
/// `warm` places the content even outside the viewport, before its props change.
fn overflowing_scrolled_cell(frames: &mut Frames, revision: u32, warm: bool, events: Vec<egui::Event>) -> (Option<Rect>, Rect, Rect) {
    let mut seen = (None, Rect::NOTHING, Rect::NOTHING);
    frames.frame(events, |ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
            Stack::new().fill().scroll(Scroll::horizontal()).show(ui, |ui, cx| {
                seen.2 = cx.rect;
                Grid::new(&[ColumnWidth::Fixed(100.0)]).cells(CellAlign::Top).show(ui, |ui, _| {
                    let view = MemoView::new("overflow", revision, |_, ui| ui.allocate_space(Vec2::new(600.0, 20.0)).1);
                    seen.0 = if warm { view.shown_out_of_view().show(ui) } else { view.show(ui) };
                    seen.1 = Block::new(Vec2::new(100.0, 20.0)).show(ui).rect;
                });
                let _ = Block::new(Vec2::new(1200.0, 20.0)).show(ui);
            });
        });
    });
    seen
}

/// Content overflowing a fixed column runs after a props change when only the overflow meets the horizontal view.
#[trial]
fn a_memoized_cells_visible_overflow_runs_after_its_props_change() {
    use craft_ui::testing::{MemoRun, last_pass_memo_runs};

    let mut frames = Frames::new();
    for _ in 0..4 {
        overflowing_scrolled_cell(&mut frames, 0, true, vec![]);
    }
    let view = overflowing_scrolled_cell(&mut frames, 0, true, vec![]).2;
    overflowing_scrolled_cell(&mut frames, 0, true, vec![pointer::moved(view.center())]);
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(-240.0, 0.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    };
    overflowing_scrolled_cell(&mut frames, 0, true, vec![wheel]);
    for _ in 0..4 {
        overflowing_scrolled_cell(&mut frames, 0, true, vec![]);
    }
    let (content, column, view) = overflowing_scrolled_cell(&mut frames, 0, true, vec![]);
    let content = content.expect("the warm run places the overflowing content");
    assert!(column.right() < view.left(), "the fixed column is outside the viewport: {column:?} {view:?}");
    assert!(content.intersects(view), "only the overflow meets the viewport: {content:?} {view:?}");
    let (changed, _, view) = overflowing_scrolled_cell(&mut frames, 1, false, vec![]);
    let runs = last_pass_memo_runs(&frames.ctx);
    assert!(runs.iter().any(|run| run.2 == MemoRun::Ran), "the changed view runs while its overflow is visible: {runs:?}");
    assert!(changed.expect("the visible overflow runs").intersects(view), "the changed content remains visible");
}

/// Far rows of a centered grid stay out of view in every run of a frame once a pass measured the rows, also when the
/// grid starts above the inherited viewport and its remaining room spans the viewport. In the first frame no pass
/// measured the rows, and a cell's whole remaining room counts as its row.
#[trial]
fn memoized_cells_far_below_a_grid_starting_above_the_view_do_not_run() {
    use craft_ui::testing::{MemoRun, last_frame_memo_runs};

    let mut frames = Frames::new();
    for (frame, revision) in [0, 0, 0, 0, 1, 2].into_iter().enumerate() {
        let mut rows = [Rect::NOTHING; 60];
        let mut view = Rect::NOTHING;
        frames.frame(vec![], |ui| {
            in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0)), |ui| {
                Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                    view = cx.rect;
                    let region = Rect::from_min_size(view.min - Vec2::new(0.0, 400.0), Vec2::new(300.0, 4000.0));
                    in_region(ui, region, |ui| {
                        Grid::new(&HALVES).fill().cells(CellAlign::Center).show(ui, |ui, _| {
                            for (row, rect) in rows.iter_mut().enumerate() {
                                if row >= 40 {
                                    let _ = MemoView::new(row, revision, |_, ui| line(&mut (), ui)).show(ui);
                                } else {
                                    let _ = Block::new(Vec2::new(100.0, 20.0)).show(ui);
                                }
                                *rect = Block::new(Vec2::new(100.0, 40.0)).show(ui).rect;
                            }
                        });
                    });
                });
            });
        });
        assert!(rows[0].top() < view.top(), "the centered grid starts above the viewport: {:?} {view:?}", rows[0]);
        assert!(rows[40..].iter().all(|row| row.top() > view.bottom()), "the memoized rows are far below the viewport");
        if frame == 0 {
            continue;
        }
        let runs = last_frame_memo_runs(&frames.ctx);
        assert!(!runs.is_empty(), "revision {revision}: the far cells take part in the frame");
        assert!(runs.iter().all(|run| run.2 == MemoRun::OutOfView), "revision {revision}: far cells stay culled in every run: {runs:?}");
    }
}
