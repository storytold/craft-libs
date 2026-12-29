use std::ops::Range;

use rayon::prelude::*;

use super::capsule_segment::{CapsuleSegment, MIN_LENGTH_SQUARED_PX};
use super::crowded_bin::CrowdedBin;

const MAX_GRID_SIDE: usize = 128;

// Bound CPU index storage by the largest grid the device path accepts
const MAX_BIN_ENTRIES: usize = MAX_GRID_SIDE * MAX_GRID_SIDE * CapsuleRaster::MAX_GPU_BIN;

// Bound the six-word geometry separately from the bin references
const SEGMENT_WORDS: usize = 6;
const MAX_SEGMENTS: usize = MAX_BIN_ENTRIES / SEGMENT_WORDS;

pub(crate) struct CapsuleRaster {
    segments: Vec<CapsuleSegment>,
    radius: f32,
    grid_side: usize,
    cell_size: [f32; 2],
    bins: Vec<Vec<u32>>,
    /// The finished pixels of each bin that [`Self::with_crowded_bins`] evaluated, or no pixels
    finished: Vec<FinishedBin>,
}

#[derive(Default)]
struct FinishedBin {
    columns: Range<u32>,
    rows: Range<u32>,
    pixels: Vec<f32>,
}

impl CapsuleRaster {
    pub(crate) const MAX_GPU_BIN: usize = 512;

    /// Index `segments` for a `w` × `h` canvas. `tile` repeats them along x and along y.
    pub fn try_new(mut segments: Vec<CapsuleSegment>, radius: f32, w: u32, h: u32, tile: [bool; 2], max_bin: usize) -> Option<Self> {
        // Keep bins at least eight pixels wide on the long axis and large enough for thick strokes
        const MIN_CELL_PX: f32 = 8.0;
        const CELL_REACHES: f32 = 4.0;

        if w == 0 || h == 0 || segments.len() > MAX_SEGMENTS {
            return None;
        }

        let radius = if radius.is_finite() { radius.max(0.0) } else { 0.0 };
        let reach = radius + 1.0;
        let grid_side = ((w.max(h) as f32 / (reach * CELL_REACHES).max(MIN_CELL_PX)) as usize).clamp(1, MAX_GRID_SIDE);
        let cell_size = [w as f32 / grid_side as f32, h as f32 / grid_side as f32];
        let mut bins: Vec<Vec<u32>> = vec![Vec::new(); grid_side * grid_side];
        let mut remaining = MAX_BIN_ENTRIES;

        let span = |start: f32, end: f32, cell: f32| {
            let first = ((start.min(end) - reach) / cell).floor() as i64;
            let last = ((start.max(end) + reach) / cell).floor() as i64;
            let limit = grid_side as i64 - 1;

            (first.max(0), last.min(limit))
        };

        let mut insert = |index: usize, segment: &CapsuleSegment| {
            let (x0, x1) = span(segment.start[0], segment.end[0], cell_size[0]);
            let (y0, y1) = span(segment.start[1], segment.end[1], cell_size[1]);
            if x0 > x1 || y0 > y1 {
                return Some(());
            }

            // Charge every translated copy against the same aggregate bin budget
            let entries = ((x1 - x0 + 1) * (y1 - y0 + 1)) as usize;
            remaining = remaining.checked_sub(entries)?;

            for gy in y0..=y1 {
                let row = gy as usize * grid_side;
                for gx in x0..=x1 {
                    let bin = bins.get_mut(row + gx as usize)?;
                    if bin.len() >= max_bin {
                        return None;
                    }

                    bin.push(index as u32);
                }
            }

            Some(())
        };

        let original_count = segments.len();
        for index in 0..original_count {
            let segment = segments[index];
            if !segment.start.iter().chain(&segment.end).all(|v| v.is_finite()) {
                continue;
            }

            if tile == [false; 2] {
                insert(index, &segment)?;
                continue;
            }

            // Place every periodic copy whose expanded bounds touch the canvas
            // The pixel loop then uses the same distance calculation for tiled and untiled strokes
            let periods = |axis: usize, period: u32| {
                let (start, end) = (f64::from(segment.start[axis]), f64::from(segment.end[axis]));
                let (period, reach) = (f64::from(period), f64::from(reach));
                if !tile[axis] {
                    // No copy along the other axis can show a stroke outside this one
                    let outside = start.max(end) < -reach || start.min(end) > period + reach;
                    return (0, if outside { -1 } else { 0 });
                }

                let first = ((-reach - start.max(end)) / period).ceil() as i64;
                let last = ((period + reach - start.min(end)) / period).floor() as i64;
                (first, last)
            };
            let (x0, x1) = periods(0, w);
            let (y0, y1) = periods(1, h);
            let copies =
                usize::try_from(x1.checked_sub(x0)?.checked_add(1)?).ok()?.checked_mul(usize::try_from(y1.checked_sub(y0)?.checked_add(1)?).ok()?)?;
            if copies > MAX_SEGMENTS - segments.len() + 1 {
                return None;
            }

            for y in y0..=y1 {
                for x in x0..=x1 {
                    let offset = [x as f64 * f64::from(w), y as f64 * f64::from(h)];
                    let translate = |point: [f32; 2]| std::array::from_fn(|axis| (f64::from(point[axis]) + offset[axis]) as f32);
                    let copy = CapsuleSegment { start: translate(segment.start), end: translate(segment.end), weight: segment.weight };

                    // Reuse the original segment's slot for its first copy
                    if x == x0 && y == y0 {
                        insert(index, &copy)?;
                        segments[index] = copy;
                    } else {
                        insert(segments.len(), &copy)?;
                        segments.try_reserve(1).ok()?;
                        segments.push(copy);
                    }
                }
            }
        }

        Some(CapsuleRaster { segments, radius, grid_side, cell_size, bins, finished: Vec::new() })
    }

    /// Evaluate every pixel of the bins that many strokes cross, for a `w` × `h` canvas. [`Self::coverage`] then reads
    /// those pixels instead of measuring each stroke of the bin. A bin whose pixels do not fit in memory is left as it is.
    pub fn with_crowded_bins(mut self, w: u32, h: u32) -> Self {
        // Fewer strokes than this are measured at each pixel
        const CROWDED: usize = 64;

        if self.bins.iter().all(|bin| bin.len() <= CROWDED) {
            return self;
        }

        let edges = |axis: usize, extent: u32| -> Vec<u32> {
            // The first pixel whose center lies in a bin or past it
            let first = |bin: usize| {
                let mut pixel = ((bin as f32 * self.cell_size[axis]) as u32).saturating_sub(1).min(extent);
                while pixel < extent && self.bin_along(axis, pixel as f32 + 0.5) < bin {
                    pixel += 1;
                }
                pixel
            };
            (0..self.grid_side).map(first).chain([extent]).collect()
        };
        let (columns, rows) = (edges(0, w), edges(1, h));
        let range = |edges: &[u32], bin: usize| match edges.get(bin..) {
            Some([first, end, ..]) => *first..*end,
            _ => 0..0,
        };
        self.finished = self
            .bins
            .par_iter()
            .enumerate()
            .map(|(index, bin)| {
                if bin.len() <= CROWDED {
                    return FinishedBin::default();
                }

                let (columns, rows) = (range(&columns, index % self.grid_side), range(&rows, index / self.grid_side));
                let crowded = CrowdedBin { segments: &self.segments, radius: self.radius, columns: columns.clone(), rows: rows.clone() };
                crowded.coverage(bin).map_or_else(FinishedBin::default, |pixels| FinishedBin { columns, rows, pixels })
            })
            .collect();
        self
    }

    /// The column or row of the bin that holds `position`
    fn bin_along(&self, axis: usize, position: f32) -> usize {
        ((position / self.cell_size[axis]) as usize).min(self.grid_side - 1)
    }

    /// Pack the built-in font's unit-weight strokes for text.wgsl. Each bin
    /// spans two adjacent offsets and contains word addresses of segment data.
    /// `None` for a visible stroke that a device cannot measure.
    pub fn text_geometry(&self) -> Option<Vec<u32>> {
        let header = 4 + self.bins.len() + 1;
        let segments = header + self.bins.iter().map(Vec::len).sum::<usize>();
        let mut words = Vec::with_capacity(segments + SEGMENT_WORDS * self.segments.len());
        words.extend([self.cell_size[0].to_bits(), self.cell_size[1].to_bits(), self.radius.to_bits(), self.grid_side as u32]);
        let mut offset = header;
        words.push(offset as u32);
        for bin in &self.bins {
            offset += bin.len();
            words.push(offset as u32);
        }
        for &index in self.bins.iter().flatten() {
            words.push(u32::try_from(segments + index as usize * SEGMENT_WORDS).ok()?);
        }
        let mut visible = vec![false; self.segments.len()];
        for &index in self.bins.iter().flatten() {
            *visible.get_mut(index as usize)? = true;
        }
        for (segment, visible) in self.segments.iter().zip(visible) {
            // A device measures in binary32, whose steps along a visible stroke must stay far below a pixel
            const PIXEL_LIMIT: f32 = (1_u32 << (f32::MANTISSA_DIGITS - 6)) as f32;
            if visible && !segment.start.iter().chain(&segment.end).all(|v| v.abs() < PIXEL_LIMIT) {
                return None;
            }

            let [x, y] = segment.start;
            let [dx, dy] = [segment.end[0] - x, segment.end[1] - y];
            let length_squared = (dx * dx + dy * dy).max(MIN_LENGTH_SQUARED_PX);
            words.extend([x, y, dx, dy, length_squared, length_squared.recip()].map(f32::to_bits));
        }
        Some(words)
    }

    /// Coverage (0..1, the strongest segment's weight) at the center of pixel `(x, y)`
    pub fn coverage(&self, x: u32, y: u32) -> f32 {
        let bin = self.bin_along(1, y as f32 + 0.5) * self.grid_side + self.bin_along(0, x as f32 + 0.5);
        if let Some(finished) = self.finished.get(bin)
            && finished.columns.contains(&x)
            && finished.rows.contains(&y)
        {
            let row = (y - finished.rows.start) as usize * finished.columns.len();
            return finished.pixels.get(row + (x - finished.columns.start) as usize).copied().unwrap_or(0.0);
        }

        let segments = self.bins.get(bin).into_iter().flatten().filter_map(|&index| self.segments.get(index as usize));
        segments.fold(0.0, |best, segment| best.max(segment.coverage(self.radius, x, y)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stroke_far_longer_than_the_canvas_has_no_gaps() {
        let long = CapsuleSegment { start: [-2e7, 32.5], end: [2e7, 32.5], weight: 1.0 };
        for count in [1, 100] {
            let raster = CapsuleRaster::try_new(vec![long; count], 1.6, 64, 64, [false; 2], usize::MAX).unwrap().with_crowded_bins(64, 64);
            assert!((0..64).all(|x| raster.coverage(x, 31) == 1.0 && raster.coverage(x, 35) == 0.0), "{count} strokes");
        }
    }

    #[test]
    fn a_device_gets_no_visible_stroke_too_long_to_measure() {
        let geometry = |reach: f32, y: f32| {
            let stroke = CapsuleSegment { start: [-reach, y], end: [reach, y], weight: 1.0 };
            CapsuleRaster::try_new(vec![stroke], 1.6, 64, 64, [false; 2], usize::MAX).unwrap().text_geometry()
        };

        assert!(geometry(1e4, 32.5).is_some());
        assert!(geometry(1e7, 32.5).is_none());
        assert!(geometry(1e7, 500.0).is_some(), "no pixel reads a stroke outside the canvas");
    }

    #[test]
    fn crowded_bins_give_the_coverage_of_their_strokes() {
        // The canvas sides are not multiples of the bins, and some bins hold few strokes
        let (w, h) = (101, 37);
        let segments: Vec<_> = (0..300)
            .map(|index| {
                let shift = index as f32 * 0.02;
                CapsuleSegment { start: [90.0 - shift, 3.0 + shift], end: [40.0, 30.0], weight: 1.0 }
            })
            .collect();
        let raster = || CapsuleRaster::try_new(segments.clone(), 0.8, w, h, [true; 2], usize::MAX).unwrap();
        let (direct, mut crowded) = (raster(), raster().with_crowded_bins(w, h));

        assert!(crowded.finished.iter().any(|bin| !bin.pixels.is_empty()) && crowded.finished.iter().any(|bin| bin.pixels.is_empty()));
        for (x, y) in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
            assert_eq!(crowded.coverage(x, y), direct.coverage(x, y), "pixel {x}, {y}");
        }

        let bin = crowded.finished.iter_mut().find(|bin| bin.pixels.iter().any(|&coverage| coverage > 0.0)).unwrap();
        // A failed allocation leaves the bin unfinished.
        let FinishedBin { columns, rows, .. } = std::mem::take(bin);
        for y in rows {
            for x in columns.clone() {
                assert_eq!(crowded.coverage(x, y), direct.coverage(x, y), "pixel {x}, {y}");
            }
        }
    }
}
