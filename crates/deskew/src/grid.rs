// Portions adapted from pdfcer (https://github.com/KenM76/pdfcer).
// Copyright (c) 2026 Ken Mantle (KenM76). MIT License; the permission notice is in LICENSE-MIT.
//! The image reduced to an ink-level grid.

use crate::image::{Image, most_common};

/// The longest side of the grid. Larger images are reduced to it.
const GRID_SIDE: u32 = 1600;

/// Grid levels at or above this are ink.
pub(crate) const INK: u8 = 128;

/// The smallest step in level whose edge votes; smaller is noise. A quarter of full ink.
pub(crate) const EDGE_STEP: u8 = 64;

/// Ink levels, 0 (paper) to 255 (full ink), on a regular grid over the image.
pub(crate) struct Grid {
    pub width: usize,
    pub height: usize,
    pub levels: Vec<u8>,
}

impl Grid {
    /// Reduce each `step` × `step` block of `image` to its strongest ink, so no line is too
    /// thin to be seen, with `step` chosen so the longer side is at most [`GRID_SIDE`]. Then
    /// clear the frame (see [`Grid::clear_frame`]). An indexed image's paper is the index most
    /// common over the page: along the border it may be a scanner's frame.
    pub(crate) fn sample(image: &Image<'_>) -> Self {
        let step = image.width().max(image.height()).div_ceil(GRID_SIDE).max(1);
        let width = image.width().div_ceil(step) as usize;
        let height = image.height().div_ceil(step) as usize;
        let mut levels = Vec::with_capacity(width.saturating_mul(height));
        let points = || (0..image.height()).step_by(step as usize).flat_map(|y| (0..image.width()).step_by(step as usize).map(move |x| (x, y)));
        let paper_index = if image.layout().indexed { most_common(points().map(|(x, y)| image.get(x, y, 0))) } else { None };
        levels.extend(points().map(|(x, y)| {
            let (right, bottom) = (x.saturating_add(step).min(image.width()), y.saturating_add(step).min(image.height()));
            let block = (y..bottom).flat_map(|y| (x..right).map(move |x| (x, y)));
            block.map(|(x, y)| image.ink_level(x, y, paper_index)).max().unwrap_or(0)
        }));
        let mut grid = Self { width, height, levels };
        grid.clear_frame();
        grid
    }

    pub(crate) fn level(&self, x: usize, y: usize) -> u8 {
        self.levels.get(y.saturating_mul(self.width).saturating_add(x)).copied().unwrap_or(0)
    }
}
