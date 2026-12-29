use super::capsule_segment::CapsuleSegment;

const MAX_GRID_SIDE: usize = 128;

// Bound CPU index storage by the largest grid the device path accepts
const MAX_BIN_ENTRIES: usize = MAX_GRID_SIDE * MAX_GRID_SIDE * CapsuleRaster::MAX_GPU_BIN;

// Bound the six-word geometry separately from the bin references
const SEGMENT_WORDS: usize = 6;
const MAX_SEGMENTS: usize = MAX_BIN_ENTRIES / SEGMENT_WORDS;

// Coincident endpoints still need a finite projection on both CPU and GPU
const MIN_LENGTH_SQUARED_PX: f32 = 1e-12;

pub(crate) struct CapsuleRaster {
    segments: Vec<CapsuleSegment>,
    radius: f32,
    grid_side: usize,
    cell_size: [f32; 2],
    bins: Vec<Vec<u32>>,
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

        Some(CapsuleRaster { segments, radius, grid_side, cell_size, bins })
    }

    /// Pack the built-in font's unit-weight strokes for text.wgsl. Each bin
    /// spans two adjacent offsets and contains word addresses of segment data.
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
        for segment in &self.segments {
            // Binary32 cannot distinguish adjacent pixels beyond its significand
            const PIXEL_LIMIT: f32 = (1_u32 << f32::MANTISSA_DIGITS) as f32;
            if !segment.start.iter().chain(&segment.end).all(|v| v.abs() < PIXEL_LIMIT) {
                return None;
            }

            let [x, y] = segment.start;
            let [dx, dy] = [segment.end[0] - x, segment.end[1] - y];
            let length_squared = (dx * dx + dy * dy).max(MIN_LENGTH_SQUARED_PX);
            words.extend([x, y, dx, dy, length_squared, length_squared.recip()].map(f32::to_bits));
        }
        Some(words)
    }

    /// Coverage (0..1, the strongest segment's weight) at pixel coordinates `(x, y)`
    pub fn coverage(&self, x: f32, y: f32) -> f32 {
        let (gx, gy) = (((x / self.cell_size[0]) as usize).min(self.grid_side - 1), ((y / self.cell_size[1]) as usize).min(self.grid_side - 1));
        let mut best = 0.0f32;
        for &index in self.bins.get(gy * self.grid_side + gx).into_iter().flatten() {
            let Some(segment) = self.segments.get(index as usize) else { continue };
            let (px, py) = (x - segment.start[0], y - segment.start[1]);
            let (dx, dy) = (segment.end[0] - segment.start[0], segment.end[1] - segment.start[1]);
            let t = ((px * dx + py * dy) / (dx * dx + dy * dy).max(MIN_LENGTH_SQUARED_PX)).clamp(0.0, 1.0);
            let d = ((px - dx * t).powi(2) + (py - dy * t).powi(2)).sqrt();
            best = best.max((self.radius - d + 0.5).clamp(0.0, 1.0) * segment.weight);
        }
        best
    }
}
