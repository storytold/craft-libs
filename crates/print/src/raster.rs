//! Print as image: the pixel grid a printed region is drawn on when it goes to the printer as a
//! picture instead of as vectors. The app draws the region with its own renderer at
//! [`RasterGrid::scale`](crate::raster::RasterGrid::scale) pixels per point, onto
//! [`RasterGrid::width`](crate::raster::RasterGrid::width) ×
//! [`RasterGrid::height`](crate::raster::RasterGrid::height) whole pixels, and places the picture
//! at [`RasterGrid::size`](crate::raster::RasterGrid::size) points.

/// The largest raster a print may draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterLimits {
    /// Pixels in the whole raster, counted before each side is rounded up to whole pixels.
    pub max_pixels: f64,
    /// Pixels along either side.
    pub max_side: u32,
}

/// The pixel grid of one printed region.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterGrid {
    /// Pixels per point.
    pub scale: f64,
    /// Width in whole pixels, at least 1.
    pub width: u32,
    /// Height in whole pixels, at least 1.
    pub height: u32,
}

impl RasterGrid {
    /// Width and height in points of the area the grid covers: the region it was made for,
    /// rounded up to whole pixels.
    pub fn size(&self) -> (f64, f64) {
        (f64::from(self.width) / self.scale, f64::from(self.height) / self.scale)
    }

    /// The resolution the grid is drawn at, in dots per inch.
    pub fn dpi(&self) -> f64 {
        self.scale * 72.0
    }
}

/// The grid a region of `width` × `height` points is drawn on at `dpi`. When the region at `dpi`
/// would exceed `limits`, the resolution drops until it fits. An error names a size that is not
/// finite or is negative, a `dpi` that is not a positive number, empty limits, or a size and
/// `dpi` so far apart that no grid can be made.
pub fn raster_grid(width: f64, height: f64, dpi: f64, limits: RasterLimits) -> Result<RasterGrid, String> {
    if !(width.is_finite() && height.is_finite() && width >= 0.0 && height >= 0.0) {
        return Err(format!("a region of {width} × {height} pt can't be printed as an image"));
    }
    if !(dpi.is_finite() && dpi > 0.0) {
        return Err(format!("a resolution of {dpi} dpi can't be printed"));
    }
    if !(limits.max_pixels.is_finite() && limits.max_pixels >= 1.0 && limits.max_side >= 1) {
        return Err("the raster limits allow no pixels".into());
    }
    let side = width.max(height);
    let area = width * height;
    let longest = f64::from(limits.max_side);
    let mut scale = dpi / 72.0;
    let budget = limits.max_pixels / area;
    if budget.is_finite() {
        scale = scale.min(budget.sqrt());
    } else if width > 0.0 && height > 0.0 {
        // The area is zero, subnormal or small enough that the budget per square point overflows;
        // take the square roots one at a time, the longer side first so no step overflows early.
        scale = scale.min(limits.max_pixels.sqrt() / side.sqrt() / width.min(height).sqrt());
    }
    if side > 0.0 {
        scale = scale.min(longest / side);
    }
    // Step down past any rounding that would put a side over the limit or leave the grid short
    // of the region. A side is at least one pixel, as in the grid returned below.
    let covers = |points: f64, scale: f64| {
        let pixels = (points * scale).ceil().max(1.0);
        points == 0.0 || (pixels <= longest && pixels / scale >= points)
    };
    while scale > 0.0 && !(covers(width, scale) && covers(height, scale)) {
        scale = scale.next_down();
    }
    if !(scale.is_finite() && scale > 0.0) {
        return Err(format!("a region of {width} × {height} pt at {dpi} dpi can't be printed as an image"));
    }
    let pixels = |points: f64| (points * scale).ceil().clamp(1.0, f64::from(limits.max_side)) as u32;
    Ok(RasterGrid { scale, width: pixels(width), height: pixels(height) })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    const ROOMY: RasterLimits = RasterLimits { max_pixels: 1.0e9, max_side: 100_000 };

    #[trial]
    fn a_region_within_the_limits_is_drawn_at_the_resolution_asked_for() {
        let grid = raster_grid(72.0, 36.0, 144.0, ROOMY).unwrap();
        assert_eq!(grid.dpi(), 144.0);
        assert_eq!((grid.width, grid.height), (144, 72));
        assert_eq!(grid.size(), (72.0, 36.0));
        // Under a square point, and exactly at the pixel budget.
        let tight = RasterLimits { max_pixels: 25.0, max_side: 1000 };
        let grid = raster_grid(0.5, 0.5, 720.0, tight).unwrap();
        assert_eq!((grid.dpi(), grid.width, grid.height), (720.0, 5, 5));
    }

    #[trial]
    fn a_part_pixel_rounds_up_so_the_grid_covers_the_whole_region() {
        let grid = raster_grid(10.25, 3.5, 72.0, ROOMY).unwrap();
        assert_eq!((grid.width, grid.height), (11, 4));
        let (w, h) = grid.size();
        assert!(w >= 10.25 && w - 10.25 < 1.0 / grid.scale, "{w}");
        assert!(h >= 3.5 && h - 3.5 < 1.0 / grid.scale, "{h}");
    }

    #[trial]
    fn the_pixel_budget_lowers_the_resolution_of_a_large_region() {
        let limits = RasterLimits { max_pixels: 4.0e6, max_side: 100_000 };
        let (width, height) = (1728.0, 2592.0);
        let grid = raster_grid(width, height, 2400.0, limits).unwrap();
        assert!(grid.dpi() < 2400.0);
        assert!(width * height * grid.scale * grid.scale <= limits.max_pixels * (1.0 + 1e-12));
        let (w, h) = grid.size();
        assert!(w >= width && h >= height);
    }

    #[trial]
    fn the_side_limit_holds_after_rounding_up() {
        let limits = RasterLimits { max_pixels: 1.0e12, max_side: 8192 };
        for width in [5000.0, 5000.3, 12_345.678, 1.0e6] {
            let grid = raster_grid(width, 2.0, 1200.0, limits).unwrap();
            assert!(grid.width <= limits.max_side, "{width} pt gave {} px", grid.width);
            assert!(grid.size().0 >= width, "{width} pt");
        }
    }

    #[trial]
    fn a_region_that_fills_the_side_limit_keeps_its_resolution() {
        let limits = RasterLimits { max_pixels: 1000.0, max_side: 10 };
        let grid = raster_grid(10.0, 10.0, 72.0, limits).unwrap();
        assert_eq!((grid.dpi(), grid.width, grid.height), (72.0, 10, 10));
    }

    #[trial]
    fn both_sides_cover_the_region_at_the_side_limit() {
        for (width, height, max_side) in [(240.0, 1.0, 1000), (3.0, 0.9, 10)] {
            let limits = RasterLimits { max_pixels: 1.0e12, max_side };
            let grid = raster_grid(width, height, 300.0, limits).unwrap();
            let (w, h) = grid.size();
            assert!(grid.width <= max_side && grid.height <= max_side, "{grid:?}");
            assert!(w >= width && h >= height, "{width} × {height} pt gave {w} × {h} pt");
        }
    }

    #[trial]
    fn the_pixel_budget_holds_when_the_area_underflows() {
        let tiny = 2.0_f64.powi(-600);
        let limits = RasterLimits { max_pixels: 1.0, max_side: 8192 };
        let grid = raster_grid(tiny, tiny, 72.0 * 2.0_f64.powi(610), limits).unwrap();
        assert_eq!(grid.scale, 2.0_f64.powi(600));
        assert_eq!((grid.width, grid.height), (1, 1));
    }

    #[trial]
    fn the_pixel_budget_holds_when_the_budget_per_point_overflows() {
        // A subnormal area, and a normal area whose budget per square point is past f64::MAX.
        let cases = [(2.0_f64.powi(-537), 1.0e200, 4.0e6, 100_000), (1.0e-150, 1.0e200, 1.0e10, u32::MAX)];
        for (side, dpi, max_pixels, max_side) in cases {
            let limits = RasterLimits { max_pixels, max_side };
            let grid = raster_grid(side, side, dpi, limits).unwrap();
            let pixels = (side * grid.scale) * (side * grid.scale);
            assert!(pixels <= max_pixels * (1.0 + 1e-12), "{side} pt gave {grid:?}");
            assert!(grid.size().0 >= side, "{side} pt gave {grid:?}");
        }
    }

    #[trial]
    fn a_region_too_small_for_a_pixel_at_the_resolution_is_one_pixel() {
        let tiny = 2.0_f64.powi(-600);
        let limits = RasterLimits { max_pixels: 1.0, max_side: 8192 };
        let grid = raster_grid(tiny, tiny, 72.0 * tiny, limits).unwrap();
        assert_eq!(grid.scale, tiny);
        assert_eq!((grid.width, grid.height), (1, 1));
    }

    #[trial]
    fn an_empty_region_is_one_pixel() {
        let grid = raster_grid(0.0, 0.0, 150.0, ROOMY).unwrap();
        assert_eq!((grid.width, grid.height), (1, 1));
    }

    #[trial]
    fn bad_sizes_resolutions_and_limits_are_refused() {
        for (w, h) in [(f64::NAN, 1.0), (1.0, f64::INFINITY), (-1.0, 1.0)] {
            assert!(raster_grid(w, h, 300.0, ROOMY).unwrap_err().contains("region"), "{w} × {h}");
        }
        // Finite, but the pixel budget per point (1e200 squared) or the dpi underflows to no scale.
        for (w, dpi) in [(1.0e200, 300.0), (72.0, f64::from_bits(1))] {
            assert!(raster_grid(w, w, dpi, ROOMY).unwrap_err().contains("region"), "{w} pt at {dpi} dpi");
        }
        for dpi in [0.0, -72.0, f64::NAN, f64::INFINITY] {
            assert!(raster_grid(72.0, 72.0, dpi, ROOMY).unwrap_err().contains("resolution"), "{dpi}");
        }
        for limits in [RasterLimits { max_pixels: 0.0, max_side: 10 }, RasterLimits { max_pixels: 100.0, max_side: 0 }] {
            assert!(raster_grid(72.0, 72.0, 300.0, limits).unwrap_err().contains("limits"), "{limits:?}");
        }
    }
}
