//! `ExtentIndex` against plain sums of a list, and `ExtentLayout` against `SpanLayout::sized`.

use craft_behavior::{ColumnKey, DisplayOrder, ExtentIndex, ExtentLayout, ItemLayout, ItemSource, ScrollPos, SizeHint, SpanLayout};
use emath::{Vec2, pos2, vec2};

/// A generator with a fixed seed (xorshift64*): every run gets the same input.
struct Draws(u64);

impl Draws {
    /// A number from 0 to `most`.
    fn upto(&mut self, most: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as usize) % (most + 1)
    }

    /// A row height below 400 points in hundredths, every fifth 0. Thousands of them add up in `f64` without rounding.
    fn height(&mut self) -> f32 {
        if self.upto(4) == 0 { 0.0 } else { self.upto(39_999) as f32 / 100.0 }
    }

    /// An extent of any size, whose sums `f64` rounds.
    fn wild(&mut self) -> f32 {
        self.upto(1_000_000) as f32 * 10.0_f32.powi(self.upto(16) as i32 - 12)
    }
}

/// The start of every extent, and the total after them, added up one by one.
fn sums(extents: &[f32]) -> Vec<f64> {
    let mut sums = vec![0.0];
    sums.extend(extents.iter().scan(0.0, |sum, &extent| {
        *sum += f64::from(extent);
        Some(*sum)
    }));
    sums
}

/// One random `set`, `insert`, `remove` or `splice` on both lists, of up to `run` rows and also past the end.
fn edit(draws: &mut Draws, index: &mut ExtentIndex, rows: &mut Vec<f32>, run: usize, extent: fn(&mut Draws) -> f32) {
    let at = draws.upto(rows.len() + 2);
    let (start, end) = (at.min(rows.len()), (at + draws.upto(run)).min(rows.len()));
    let given: Vec<f32> = (0..draws.upto(run)).map(|_| extent(draws)).collect();
    match draws.upto(3) {
        0 => {
            let one = extent(draws);
            index.set(at, one);
            if let Some(row) = rows.get_mut(at) {
                *row = one;
            }
        }
        1 => {
            index.insert(at, given.iter().copied());
            rows.splice(start..start, given);
        }
        2 => {
            index.remove(at..end.max(at));
            rows.drain(start..end);
        }
        _ => {
            index.splice(at..end.max(at), given.iter().copied());
            rows.splice(start..end, given);
        }
    }
}

/// The row whose start is at or before `pos` and whose end is after it, by a scan.
fn holding(sums: &[f64], pos: f64) -> Option<(usize, f64)> {
    sums.windows(2).position(|row| row[0] <= pos && pos < row[1]).map(|row| (row, pos - sums[row]))
}

#[test]
fn every_start_total_and_position_equals_plain_sums_through_random_edits() {
    let mut draws = Draws(0x5eed_9a7f);
    // From nothing with an edit of a few rows at a time, and from a tree of several levels with edits across many leaves.
    for (first, run, steps) in [(0, 4, 1_500), (3_000, 700, 150)] {
        let mut rows: Vec<f32> = (0..first).map(|_| draws.height()).collect();
        let mut index = ExtentIndex::new(rows.iter().copied());
        for step in 0..steps {
            edit(&mut draws, &mut index, &mut rows, run, Draws::height);
            let sums = sums(&rows);
            assert_eq!((index.len(), index.total()), (rows.len(), sums[rows.len()]), "step {step}");
            for (at, &extent) in rows.iter().enumerate() {
                assert_eq!((index.start(at), index.extent(at)), (sums[at], extent), "row {at}, step {step}");
            }
            for _ in 0..8 {
                let edge = sums[draws.upto(rows.len())];
                for pos in [edge, edge - 0.004, edge + 0.004, draws.upto(1_000) as f64 / 1_000.0 * index.total()] {
                    assert_eq!(index.at(pos), holding(&sums, pos), "position {pos}, step {step}");
                }
            }
        }
    }
}

/// The extents differ so much in size that `f64` sums depend on the order they are added in: an index that added and
/// subtracted `f64`s would keep a trace of its edits.
#[test]
fn the_sums_after_random_edits_are_those_of_a_new_index_over_the_same_extents() {
    let mut draws = Draws(0x5eed_9a7f);
    let mut rows: Vec<f32> = (0..2_000).map(|_| draws.wild()).collect();
    let mut index = ExtentIndex::new(rows.iter().copied());
    for _ in 0..1_000 {
        edit(&mut draws, &mut index, &mut rows, 9, Draws::wild);
    }
    // Rows that measure anew many times over while none comes or goes, so nothing adds their sums up afresh.
    for _ in 0..5_000 {
        let (at, extent) = (draws.upto(rows.len() - 1), draws.wild());
        index.set(at, extent);
        rows[at] = extent;
    }
    let fresh = ExtentIndex::new(rows.iter().copied());
    assert_eq!(index.total(), fresh.total());
    for at in 0..rows.len() {
        assert_eq!(index.start(at), fresh.start(at), "row {at}");
        let pos = fresh.start(at) * 1.000_1;
        assert_eq!(index.at(pos), fresh.at(pos), "position {pos}");
    }
    rows.reverse();
    assert_eq!(ExtentIndex::new(rows).total(), fresh.total(), "nor does the order of the rows change the total");
}

#[test]
fn positions_and_rows_outside_the_index_have_a_defined_answer() {
    let mut empty = ExtentIndex::default();
    empty.set(0, 5.0);
    empty.remove(0..3);
    assert_eq!((empty.at(0.0), empty.span(0.0, 10.0), empty.total()), (None, 0..0, 0.0));

    let mut index = ExtentIndex::new([0.0, 10.0, 0.0, 0.0, 5.0, 0.0]);
    assert_eq!((index.at(0.0), index.at(10.0)), (Some((1, 0.0)), Some((4, 0.0))), "a row of extent 0 holds no position");
    for pos in [-0.5, 15.0, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        assert_eq!(index.at(pos), None, "{pos}");
    }
    assert_eq!((index.start(6), index.start(usize::MAX), index.extent(6)), (15.0, 15.0, 0.0));
    index.set(6, 9.0);
    index.insert(usize::MAX, [f32::NAN, -3.0]);
    index.remove(7..usize::MAX);
    index.remove(index.len()..2);
    assert_eq!((index.len(), index.total()), (7, 15.0), "only the row inside the range went");
    index.insert(3, [f32::INFINITY, f32::MAX]);
    assert!(index.total().is_finite() && index.start(5) > index.start(4), "an endless row keeps its place in the order");
}

#[test]
fn the_last_of_fifty_thousand_tall_rows_starts_exactly_at_its_place() {
    let index = ExtentIndex::new(std::iter::repeat_n(400.0, 50_000));
    let last = 49_999.0 * 400.0;
    assert_eq!((index.start(49_999), index.at(last), index.at(last - 0.25)), (last, Some((49_999, 0.0)), Some((49_998, 399.75))));
}

/// Rows with a height each, or rows that measure themselves.
struct Rows {
    heights: Vec<f32>,
    auto: bool,
    indexed: bool,
}

impl DisplayOrder<usize> for Rows {
    fn len(&self) -> usize {
        self.heights.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }
}

impl ItemSource<usize> for Rows {
    fn size_hint(&self, at: usize) -> SizeHint {
        if self.auto { SizeHint::Auto } else { SizeHint::Height(self.heights[at]) }
    }

    fn indexed_auto_rows(&self) -> bool {
        self.indexed
    }
}

/// Asserts that the two layouts answer every method of the trait alike, at the edges of rows and at random points.
fn assert_alike(draws: &mut Draws, extent: &ExtentLayout, span: &SpanLayout, rows: usize) {
    assert_eq!(extent.content_size(), span.content_size());
    assert_eq!((extent.mirrors(), extent.nav(), extent.item_count(rows)), (span.mirrors(), span.nav(), span.item_count(rows)));
    assert_eq!((extent.row_len(0), extent.column_shift(0, 1), extent.auto_widths()), (span.row_len(0), span.column_shift(0, 1), span.auto_widths()));
    assert_eq!((extent.grid().is_none(), extent.first_navigable()), (span.grid().is_none(), span.first_navigable()));
    assert_eq!(extent.column_count(), span.column_count());
    for column in 0..=span.column_count() {
        assert_eq!((extent.column_key(column), extent.column_shown(column)), (span.column_key(column), span.column_shown(column)));
    }
    for _ in 0..40 {
        let row = draws.upto(rows);
        // A quarter of a point off the row's edge, or on it: the offsets a wheel or a drag gives.
        let edge = span.rect(row, ScrollPos::default()).top();
        let offset = ScrollPos { x: draws.upto(80) as f64 / 4.0, y: f64::from(edge) + draws.upto(2) as f64 / 4.0 - 0.25 };
        let view = vec2(120.0, draws.upto(900) as f32);
        let (mut shown, mut expected) = (Vec::new(), Vec::new());
        extent.visible(offset, view, &mut shown);
        span.visible(offset, view, &mut expected);
        assert_eq!(shown, expected, "rows of {view:?} at {offset:?}");
        assert_eq!(extent.rect(row, offset).min, span.rect(row, offset).min, "row {row}, also the one past the last");
        if row < rows {
            assert_eq!(extent.rect(row, offset), span.rect(row, offset), "row {row}");
            let (mut cells, mut expected) = (Vec::new(), Vec::new());
            extent.cells(row, offset, &mut cells);
            span.cells(row, offset, &mut expected);
            assert_eq!(cells, expected, "cells of row {row}");
        }
        assert_eq!((extent.is_auto(row), extent.shown(row), extent.frozen_band(row)), (span.is_auto(row), span.shown(row), span.frozen_band(row)));
        for point in [pos2(0.0, 0.0), pos2(draws.upto(160) as f32 - 20.0, draws.upto(900) as f32 - 100.0)] {
            assert_eq!(extent.hit(point, offset), span.hit(point, offset), "{point:?} at {offset:?}");
            assert_eq!(extent.drop_hit(point, offset), span.drop_hit(point, offset));
            assert_eq!(extent.column_at(point, offset), span.column_at(point, offset));
        }
    }
}

/// What the collection does to a layout in a pass, in its order: columns, kept heights, kept widths, new heights.
fn dress(draws: &mut Draws, rows: usize, layouts: [&mut dyn ItemLayout; 2]) {
    let lead = draws.upto(12) as f32;
    let columns: Vec<_> = (0..draws.upto(3)).map(|at| (ColumnKey::index(at as u32), draws.upto(60) as f32)).collect();
    let kept: Vec<(usize, f32)> = (0..rows).filter(|at| at % 3 != 0).map(|at| (at, draws.height())).collect();
    let height = draws.height() + 1.0;
    for layout in layouts {
        layout.set_column_lead(lead);
        layout.set_columns(&columns);
        if !layout.measured_indexed(&mut || kept.iter().rev().copied().collect()) {
            layout.measured(&|at| kept.iter().find(|(row, _)| *row == at).map(|(_, height)| *height));
        }
        for at in (0..rows).step_by(5) {
            layout.set_fit(at, Some(30.0 + at as f32));
        }
        layout.set_fit(5, None);
        layout.set_width(0, 10.0, 5.0);
        layout.set_view(Vec2::splat(100.0), ScrollPos::default());
        for at in [rows / 2, rows] {
            layout.set_height(at, height);
        }
    }
}

#[test]
fn an_extent_layout_places_rows_as_a_sized_span_layout_does() {
    const ROW_H: f32 = 21.3;
    let mut draws = Draws(0x5eed_9a7f);
    for rows in [0, 1, 2, 7, 90, 400] {
        for (auto, indexed) in [(false, false), (true, false), (true, true)] {
            // The first row is never of height 0: `SpanLayout` takes a hit at the very top for such a row.
            let heights = (0..rows).map(|at| if auto || at == 0 || draws.upto(2) == 0 { ROW_H } else { draws.height() }).collect();
            let source = Rows { heights, auto, indexed };
            let mut span = SpanLayout::sized(&source, 100.0, ROW_H);
            let mut extent = ExtentLayout::new(ExtentIndex::new(source.heights.iter().copied()), 100.0);
            if auto {
                (span, extent) = (span.tree(), extent.auto_rows().tree());
            }
            assert_alike(&mut draws, &extent, &span, rows);
            dress(&mut draws, rows, [&mut extent, &mut span]);
            assert_alike(&mut draws, &extent, &span, rows);
        }
    }
}

/// The collection keeps the heights it measured under this key. `SpanLayout` has none: after a resize it places rows by
/// the heights of the old width until they are measured again.
#[test]
fn heights_measured_at_one_width_are_not_kept_for_another() {
    let layout = |width| ExtentLayout::new(ExtentIndex::new([20.0]), width).auto_rows();
    let widened = layout(100.0).columns(vec![(ColumnKey::index(0), 300.0)]);
    assert_eq!(layout(100.0).height_cache_key(), layout(100.0).height_cache_key());
    assert_ne!(layout(100.0).height_cache_key(), layout(300.0).height_cache_key());
    assert_eq!(widened.height_cache_key(), layout(300.0).height_cache_key(), "columns that widen the rows count");
}

#[test]
fn a_span_takes_neither_the_row_that_starts_at_its_end_nor_rows_of_no_extent_at_its_ends() {
    let index = ExtentIndex::new([10.0, 0.0, 10.0]);
    assert_eq!((index.span(0.0, 10.0), index.span(10.0, 20.0)), (0..1, 2..3));
    assert_eq!((index.span(9.75, 10.25), index.span(-5.0, 0.0), index.span(20.0, 30.0)), (0..3, 0..0, 0..0));
    let hidden_ends = ExtentIndex::new([0.0, 10.0, 0.0]);
    assert_eq!((hidden_ends.span(0.0, 10.0), hidden_ends.span(-1.0, 10.0)), (1..2, 1..2));
}

/// The parts a sum counts in: 2^-40 point.
const PART: f64 = 1.0 / (1_u64 << 40) as f64;

#[test]
fn extents_and_sums_round_to_the_nearest_and_positions_between_parts_find_their_row() {
    let kept = |parts: f64| f64::from(ExtentIndex::new([(parts * PART) as f32]).extent(0)) / PART;
    assert_eq!([0.499, 0.5, 1.25, 1.5, 1.75].map(kept), [0.0, 1.0, 1.0, 2.0, 2.0]);
    // From 2^14 points an `f64` counts in four parts.
    let long = 16_384.0;
    for (parts, rounded) in [(1, 0.0), (2, 0.0), (3, 4.0), (5, 4.0), (6, 8.0), (7, 8.0)] {
        let index = ExtentIndex::new([long, (f64::from(parts) * PART) as f32, 1.0]);
        assert_eq!(index.start(2), f64::from(long) + rounded * PART, "{parts} parts more");
    }
    let small = ExtentIndex::new(std::iter::repeat_n(PART as f32, 4));
    assert_eq!((small.span(0.0, 1.5 * PART), small.span(0.0, 2.0 * PART), small.span(1.5 * PART, 2.5 * PART)), (0..2, 0..2, 1..3));
    assert_eq!(small.at(1.5 * PART), Some((1, 0.5 * PART)));
}

/// A tree four levels high, so that a sum left stale on any level of it shows.
#[test]
fn changes_deep_in_a_long_index_reach_every_sum_above_them() {
    let mut draws = Draws(0x5eed_9a7f);
    let mut rows: Vec<f32> = (0..40_000).map(|_| draws.height()).collect();
    let mut index = ExtentIndex::new(rows.iter().copied());
    for step in 0..60 {
        for _ in 0..20 {
            let (at, height) = (draws.upto(rows.len() - 1), draws.height());
            index.set(at, height);
            rows[at] = height;
        }
        edit(&mut draws, &mut index, &mut rows, 40, Draws::height);
        let sums = sums(&rows);
        assert_eq!((index.len(), index.total()), (rows.len(), sums[rows.len()]), "step {step}");
        for _ in 0..200 {
            let at = draws.upto(rows.len());
            let pos = sums[at] + 0.25;
            let row = sums.partition_point(|&start| start <= pos) - 1;
            assert_eq!(index.start(at), sums[at], "row {at}, step {step}");
            assert_eq!(index.at(pos), (row < rows.len()).then(|| (row, pos - sums[row])), "position {pos}, step {step}");
        }
    }
}
