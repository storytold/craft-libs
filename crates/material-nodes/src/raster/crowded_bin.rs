use std::ops::Range;

use super::CapsuleSegment;

/// The strokes that share one grid cell, for a cell that too many of them cross to measure each at every pixel.
pub(super) struct CrowdedBin<'a> {
    pub segments: &'a [CapsuleSegment],
    pub radius: f32,
    /// The pixels whose centers lie in the cell
    pub columns: Range<u32>,
    pub rows: Range<u32>,
}

/// A block of pixels: the first column and row, and one past the last
type Block = [u32; 4];

impl CrowdedBin<'_> {
    /// The coverage of each pixel in row order, or `None` without memory for it. A block of pixels keeps only the
    /// strokes that can be nearest somewhere in it, so strokes that lie on one another cost time along their shared
    /// edge and not over the whole cell.
    pub fn coverage(&self, candidates: &[u32]) -> Option<Vec<f32>> {
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(self.columns.len().checked_mul(self.rows.len())?).ok()?;
        pixels.resize(self.columns.len() * self.rows.len(), 0.0);

        let mut blocks = vec![([self.columns.start, self.rows.start, self.columns.end, self.rows.end], candidates.to_vec())];
        while let Some((block @ [x0, y0, x1, y1], candidates)) = blocks.pop() {
            if x0 >= x1 || y0 >= y1 {
                continue;
            }

            let Some((solid, visible)) = self.visible(block, &candidates) else { continue };
            // Splitting a block costs more than measuring a few strokes at each of its pixels
            const FEW: usize = 16;
            if solid.is_some() || visible.len() <= FEW || (x1 - x0 == 1 && y1 - y0 == 1) {
                self.paint(&mut pixels, block, |x, y| solid.unwrap_or_else(|| self.strongest(&visible, x, y)));
                continue;
            }

            let (x, y) = (x0.midpoint(x1), y0.midpoint(y1));
            blocks.extend([[x0, y0, x, y], [x, y0, x1, y], [x0, y, x, y1]].map(|quarter| (quarter, visible.clone())));
            blocks.push(([x, y, x1, y1], visible));
        }
        Some(pixels)
    }

    /// The strokes that can set the coverage of a pixel in `block`, and the coverage itself when one stroke covers the
    /// block completely. `None` when no stroke reaches the block.
    fn visible(&self, [x0, y0, x1, y1]: Block, candidates: &[u32]) -> Option<(Option<f32>, Vec<u32>)> {
        // More than the rounding of a distance and of the radius
        const TOLERANCE_PX: f64 = 0.01;

        let center = [f64::from(x0 + x1) * 0.5, f64::from(y0 + y1) * 0.5];
        let half_diagonal = f64::from(x1 - x0 - 1).hypot(f64::from(y1 - y0 - 1)) * 0.5;
        let radius = f64::from(self.radius);
        let measured: Vec<(u32, f64, f32)> = candidates
            .iter()
            .filter_map(|&index| self.segments.get(index as usize).map(|segment| (index, segment.distance(center), segment.weight)))
            .collect();

        // Only a stroke with the largest weight can hide the others
        let weight = measured.iter().map(|(_, _, weight)| *weight).fold(0.0, f32::max);
        let nearest = measured.iter().filter(|(_, _, w)| *w == weight).map(|(_, distance, _)| *distance).fold(f64::INFINITY, f64::min);
        if nearest + half_diagonal <= radius - 0.5 - TOLERANCE_PX {
            return Some((Some(weight), Vec::new()));
        }

        let reach = (nearest + half_diagonal).min(radius + 0.5) + half_diagonal + TOLERANCE_PX;
        let visible: Vec<u32> = measured.iter().filter(|(_, distance, _)| *distance <= reach).map(|(index, ..)| *index).collect();
        (!visible.is_empty()).then_some((None, visible))
    }

    fn strongest(&self, candidates: &[u32], x: u32, y: u32) -> f32 {
        candidates
            .iter()
            .filter_map(|&index| self.segments.get(index as usize))
            .fold(0.0, |best, segment| best.max(segment.coverage(self.radius, x, y)))
    }

    fn paint(&self, pixels: &mut [f32], [x0, y0, x1, y1]: Block, value: impl Fn(u32, u32) -> f32) {
        for y in y0..y1 {
            let row = (y - self.rows.start) as usize * self.columns.len();
            let [first, end] = [x0, x1].map(|x| row + (x - self.columns.start) as usize);
            for (pixel, x) in pixels.get_mut(first..end).into_iter().flatten().zip(x0..) {
                *pixel = value(x, y);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::capsule_segment::MEASURED;
    use super::*;

    /// The coverage of a 64-pixel cell, with the number of times a stroke was measured
    fn cooked(segments: &[CapsuleSegment], radius: f32) -> (Vec<f32>, usize) {
        let bin = CrowdedBin { segments, radius, columns: 64..128, rows: 0..64 };
        let candidates: Vec<u32> = (0..segments.len() as u32).collect();
        MEASURED.set(0);
        let coverage = bin.coverage(&candidates).unwrap();
        (coverage, MEASURED.get())
    }

    fn direct(segments: &[CapsuleSegment], radius: f32) -> Vec<f32> {
        let bin = CrowdedBin { segments, radius, columns: 64..128, rows: 0..64 };
        let candidates: Vec<u32> = (0..segments.len() as u32).collect();
        (0..64).flat_map(|y| (64..128).map(move |x| (x, y))).map(|(x, y)| bin.strongest(&candidates, x, y)).collect()
    }

    #[test]
    fn strokes_on_one_another_are_not_measured_at_every_pixel() {
        for radius in [0.2, 9.0] {
            let segments: Vec<_> = (0..2000)
                .map(|index| {
                    let shift = (index % 50) as f32 * 0.01;
                    CapsuleSegment { start: [80.0 + shift, 20.0], end: [110.0, 40.0 + shift], weight: 1.0 }
                })
                .collect();
            let (coverage, measured) = cooked(&segments, radius);

            assert_eq!(coverage, direct(&segments, radius), "radius {radius}");
            assert!(measured * 2 < coverage.len() * segments.len(), "radius {radius}: {measured} measurements");
        }
    }

    #[test]
    fn a_nearer_faint_stroke_does_not_hide_a_strong_one() {
        let stroke = |y: f32, weight| CapsuleSegment { start: [70.0, y], end: [120.0, y], weight };
        // The faint strokes alone reach the pixels above the strong ones
        let segments: Vec<_> =
            (0..20).flat_map(|index| [(30.0, 0.25), (32.0, 1.0)].map(|(y, weight)| stroke(y + index as f32 * 0.1, weight))).collect();
        let (coverage, _) = cooked(&segments, 3.0);

        assert_eq!(coverage, direct(&segments, 3.0));
        assert!(coverage.contains(&1.0) && coverage.contains(&0.0));
    }
}
