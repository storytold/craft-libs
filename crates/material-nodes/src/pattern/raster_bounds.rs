use super::{TILE_SIDE, coordinates::PixelPlanes};

/// CPU scanlines and GPU tile bins share the same conservative stamp coverage.
#[derive(Default)]
pub(super) struct RasterBounds {
    pub rect: [[u32; 2]; 2],
    strips: Vec<[u32; 2]>,
}

impl RasterBounds {
    /// Return the number of pixel candidates in the clipped strips.
    pub fn prepare(&mut self, bounds: [[u32; 2]; 2], planes: Option<&PixelPlanes>) -> u64 {
        self.strips.clear();
        self.rect = planes.map_or(bounds, |p| p.clip(bounds));
        let [[left, right], [top, bottom]] = self.rect;
        if left >= right || top >= bottom {
            return 0;
        }

        // Aligned stamps already have exact spans. Small copies cost less to test directly
        let Some(planes) = planes.filter(|p| !p.is_aligned() && right - left > TILE_SIDE) else {
            return u64::from(right - left) * u64::from(bottom - top);
        };

        // A long diagonal stamp can cover only a small fraction of its bounding box
        let mut samples = 0;
        for tile in top / TILE_SIDE..bottom.div_ceil(TILE_SIDE) {
            let first = top.max(tile * TILE_SIDE);
            let end = bottom.min((tile + 1) * TILE_SIDE);
            let span = planes.clip_strip([left, right], [first, end]);
            samples += u64::from(span[1] - span[0]) * u64::from(end - first);
            self.strips.push(span);
        }
        samples
    }

    pub fn columns(&self, tile_row: u32) -> [u32; 2] {
        let index = tile_row - self.rect[1][0] / TILE_SIDE;
        self.strips.get(index as usize).copied().unwrap_or(self.rect[0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pattern::{footprint::Footprint, region::Region};

    #[test]
    fn clipped_strips_keep_every_sample_in_both_interpolation_lanes() {
        let region = Region::new([0.0, 1.0, 0.0, 1.0]).unwrap();
        let canvas = [123, 87];
        let mut coverage = RasterBounds::default();
        for (center, size) in [([0.45, 0.53], [0.83_f32, 0.019_f32]), ([0.05, 0.9], [-0.08, 1.2]), ([0.47, 0.5], [0.61, -0.75])] {
            for turn in 0..32 {
                let (sine, cosine) = (turn as f32 * std::f32::consts::TAU / 32.0).sin_cos();
                let [w, h] = size.map(|s| s.abs() * 0.5);
                let radius = [w * cosine.abs() + h * sine.abs(), w * sine.abs() + h * cosine.abs()];
                let frame = Footprint { sine, cosine, radius };
                let planes = PixelPlanes::new(&frame, &region, center, size, canvas).unwrap();
                let bounds = region.bounds(center, radius, canvas);
                let [[left, right], [top, bottom]] = planes.clip(bounds);

                coverage.prepare(bounds, Some(&planes));

                for y in top..bottom {
                    let [start, end] = coverage.columns(y / TILE_SIDE);
                    let row = planes.row(y);
                    for x in (left..start).chain(end..right) {
                        assert!(row(x).is_none(), "lost ({x}, {y}) at turn {turn} for {size:?}");
                    }
                }
            }
        }
    }
}
