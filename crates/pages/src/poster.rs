//! A poster's grid of overlapping sheets, ordered across each row and then down.
//! Dimensions are in points after scaling, with offsets measured from the artwork's top left.
//! [`label`] has the line each sheet carries to say where it goes.

pub mod label;

/// The grid for one poster or artboard. Each sheet shows a full tile including its overlap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PosterGrid {
    /// Number of tiles across the artwork.
    pub columns: usize,
    /// Number of rows down the artwork.
    pub rows: usize,
    first: [f64; 2],
    step: [f64; 2],
}

/// Why a poster cannot be laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PosterError {
    /// Invalid dimensions or grid origin.
    Geometry,
    /// The overlap must be nonnegative and smaller than half the shorter tile edge.
    Overlap,
    /// The poster would exceed the caller's sheet limit.
    SheetLimit,
}

impl PosterGrid {
    /// Cover an artwork of `extent` with sheets of printable size `tile`. If supplied,
    /// `origin` anchors the grid to a point on the artwork instead of its top-left corner.
    /// The limit applies to this poster, before any individual sheets are selected.
    pub fn new(extent: [f64; 2], tile: [f64; 2], overlap: f64, origin: Option<[f64; 2]>, limit: usize) -> Result<Self, PosterError> {
        if tile.iter().any(|v| !v.is_finite() || *v <= 0.0)
            || extent.iter().any(|v| v.is_nan() || *v < 0.0)
            || origin.is_some_and(|p| p.iter().any(|v| !v.is_finite()))
        {
            return Err(PosterError::Geometry);
        }
        if !overlap.is_finite() || overlap < 0.0 || overlap * 2.0 >= tile[0].min(tile[1]) {
            return Err(PosterError::Overlap);
        }
        let step = tile.map(|v| v - overlap);
        let axis = |i: usize| {
            let (first, count) = if let Some(point) = origin {
                // Translating the grid by whole steps doesn't move any printable window.
                // Reduce large ruler origins before computing indices to avoid cancellation.
                let anchor = point[i].rem_euclid(step[i]);
                const EPS: f64 = 1e-6;
                let first = ((overlap - tile[i] - anchor) / step[i] + EPS).floor() + 1.0;
                let last = ((extent[i] - overlap - anchor) / step[i] - EPS).ceil() - 1.0;
                (anchor + first * step[i], last - first + 1.0)
            } else {
                (0.0, ((extent[i] - overlap) / step[i]).ceil())
            };
            let count = count.max(1.0);
            if !first.is_finite() || !count.is_finite() || count >= usize::MAX as f64 {
                return Err(PosterError::SheetLimit);
            }
            Ok((first, count as usize))
        };
        let (x, columns) = axis(0)?;
        let (y, rows) = axis(1)?;
        if columns.checked_mul(rows).is_none_or(|n| n > limit) {
            return Err(PosterError::SheetLimit);
        }
        Ok(Self { columns, rows, first: [x, y], step })
    }

    /// The left and top of the tile at this column and row, counted from zero.
    pub fn offset(&self, column: usize, row: usize) -> [f64; 2] {
        [self.first[0] + column as f64 * self.step[0], self.first[1] + row as f64 * self.step[1]]
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{PosterError, PosterGrid};
    use craft_ui::testing::trial;

    #[trial]
    fn exact_edges_overlap_and_offset_origin_select_the_expected_poster_sheets() {
        let grid = PosterGrid::new([280.0, 100.0], [100.0; 2], 10.0, None, 3).unwrap();
        assert_eq!((grid.columns, grid.rows), (3, 1));
        assert_eq!(grid.offset(2, 0), [180.0, 0.0]);
        for x in [-8955.0, 45.0, 9045.0] {
            let grid = PosterGrid::new([280.0, 190.0], [100.0; 2], 10.0, Some([x, 0.0]), 8).unwrap();
            assert_eq!((grid.columns, grid.rows), (4, 2));
            assert_eq!(grid.offset(0, 0), [-45.0, 0.0]);
            assert_eq!(grid.offset(3, 1), [225.0, 90.0]);
        }
    }

    #[trial]
    fn reject_invalid_and_oversized_posters_before_allocating_sheets() {
        let plan = |extent, overlap, limit| PosterGrid::new(extent, [100.0; 2], overlap, None, limit);
        assert_eq!(plan([3200.0; 2], 0.0, 1024).unwrap().rows, 32);
        assert_eq!(plan([3200.0; 2], 0.0, 1000), Err(PosterError::SheetLimit));
        assert_eq!(plan([f64::MAX; 2], 0.0, 1024), Err(PosterError::SheetLimit));
        assert_eq!(plan([f64::INFINITY, 100.0], 0.0, 1024), Err(PosterError::SheetLimit));
        assert_eq!(plan([100.0; 2], 50.0, 1024), Err(PosterError::Overlap));
        assert_eq!(plan([f64::NAN, 100.0], 0.0, 1024), Err(PosterError::Geometry));
    }
}
