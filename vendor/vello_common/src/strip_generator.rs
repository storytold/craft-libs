// Copyright 2025 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Abstraction for generating strips from paths.

use crate::clip::{PathDataRef, intersect};
use crate::fearless_simd::Level;
use crate::flatten::{FlattenCtx, Line};
use crate::geometry::RectU16;
use crate::kurbo::{Affine, PathEl, Rect, Stroke};
use crate::peniko::Fill;
use crate::strip::Strip;
use crate::tile::{Tile, Tiles};
use crate::{flatten, rect, strip};
use alloc::vec::Vec;
use peniko::kurbo::StrokeCtx;

/// A storage for storing strip-related data.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct StripStorage {
    /// The strips in the storage.
    pub strips: Vec<Strip>,
    /// The alphas in the storage.
    pub alphas: Vec<u8>,
    generation_mode: GenerationMode,
}

/// The generation mode of the strip storage.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub enum GenerationMode {
    #[default]
    /// Clear strips before generating the new ones.
    Replace,
    /// Don't clear strips, append to the existing buffer.
    Append,
    /// Truncate strips to the given index before generating new ones,
    /// preserving strips in `[0..n]`.
    ReplaceAfter(usize),
}

impl StripStorage {
    /// Create a new strip storage with the given generation mode.
    pub fn new(generation_mode: GenerationMode) -> Self {
        Self {
            strips: Vec::new(),
            alphas: Vec::new(),
            generation_mode,
        }
    }

    /// Reset the storage.
    pub fn clear(&mut self) {
        self.strips.clear();
        self.alphas.clear();
    }

    /// Get the current generation mode.
    pub fn generation_mode(&self) -> GenerationMode {
        self.generation_mode
    }

    /// Set the generation mode of the storage.
    pub fn set_generation_mode(&mut self, mode: GenerationMode) {
        self.generation_mode = mode;
    }

    /// Whether the strip storage is empty.
    pub fn is_empty(&self) -> bool {
        self.strips.is_empty() && self.alphas.is_empty()
    }

    /// Craft patch (image masks and the soft mask): whether the strips of a path cover any part of a
    /// pixel of a `width` x `height` surface. The tiles at its right and bottom edge can reach past
    /// it, and what they store there is not on the surface.
    pub fn covers_surface(&self, width: u16, height: u16) -> bool {
        self.strips.windows(2).any(|pair| {
            let (strip, next) = (&pair[0], &pair[1]);
            let rows = usize::from(height.saturating_sub(strip.y).min(Tile::HEIGHT));
            let alphas = &self.alphas[strip.alpha_idx() as usize..next.alpha_idx() as usize];
            let columns = alphas.chunks_exact(usize::from(Tile::HEIGHT));
            // The gap up to the next strip of the row is filled without alphas.
            let gap = usize::from(strip.x) + columns.len();
            let filled = next.fill_gap() && next.y == strip.y && gap < usize::from(next.x);
            (filled && gap < usize::from(width) && rows > 0)
                || columns
                    .take(usize::from(width.saturating_sub(strip.x)))
                    .any(|column| column[..rows].iter().any(|&alpha| alpha != 0))
        })
    }

    /// PdfCraft patch (2): whether these strips have room for the coverage of one more path on a
    /// `width` x `height` surface, which covers at most the whole surface (twice, to be safe). A
    /// strip packs its index into the alphas in 31 bits and [`Strip::new`] asserts that it fits:
    /// a scene that painted past it (a form drawn 2^22 times over) panicked.
    pub fn room_for_path(&self, width: u16, height: u16) -> bool {
        self.room_for_path_within(width, height, MAX_ALPHAS)
    }

    /// [`room_for_path`](Self::room_for_path) with a scene kept to `max_alphas` coverage values
    /// (never more than a strip's index can reach).
    pub fn room_for_path_within(&self, width: u16, height: u16, max_alphas: usize) -> bool {
        self.room_for_paths_within(width, height, 1, max_alphas)
    }

    /// Craft patch (image masks and the soft mask):
    /// [`room_for_path_within`](Self::room_for_path_within) for `paths` more paths. Coverage is
    /// stored in whole tiles, so the surface is rounded up to them.
    pub fn room_for_paths_within(
        &self,
        width: u16,
        height: u16,
        paths: usize,
        max_alphas: usize,
    ) -> bool {
        let columns = usize::from(width).next_multiple_of(usize::from(Tile::WIDTH));
        let rows = usize::from(height).next_multiple_of(usize::from(Tile::HEIGHT));
        // The largest surface rounds up to 2^32, which a 32-bit `usize` can't hold.
        let surface = columns.saturating_mul(rows);
        let most = surface.saturating_mul(2).saturating_mul(paths);
        self.alphas.len().saturating_add(most) < max_alphas.min(MAX_ALPHAS)
    }

    /// Extend the current strip storage with the data from another storage.
    pub fn extend(&mut self, other: &Self) {
        self.strips.extend(&other.strips);
        self.alphas.extend(&other.alphas);
    }
}

/// PdfCraft patch (2): the most coverage (alpha) values a strip index can reach (31 bits; the
/// top bit of [`Strip`]'s packed index is its fill-gap flag).
const MAX_ALPHAS: usize = 1 << 31;

/// An object for easily generating strips for a filled/stroked path.
#[derive(Debug)]
pub struct StripGenerator {
    pub(crate) level: Level,
    line_buf: Vec<Line>,
    flatten_ctx: FlattenCtx,
    stroke_ctx: StrokeCtx,
    temp_storage: StripStorage,
    tiles: Tiles,
    width: u16,
    height: u16,
}

impl StripGenerator {
    /// Create a new strip generator.
    pub fn new(width: u16, height: u16, level: Level) -> Self {
        Self {
            level,
            line_buf: Vec::new(),
            tiles: Tiles::new(level, height),
            flatten_ctx: FlattenCtx::default(),
            stroke_ctx: StrokeCtx::default(),
            temp_storage: StripStorage::default(),
            width,
            height,
        }
    }

    /// Get this strip generator's viewport width.
    #[inline(always)]
    pub fn width(&self) -> u16 {
        self.width
    }

    /// Get this strip generator's viewport height.
    #[inline(always)]
    pub fn height(&self) -> u16 {
        self.height
    }

    /// Generate the strips for a filled path.
    pub fn generate_filled_path(
        &mut self,
        path: impl IntoIterator<Item = PathEl>,
        fill_rule: Fill,
        transform: Affine,
        aliasing_threshold: Option<u8>,
        strip_storage: &mut StripStorage,
        clip_path: Option<PathDataRef<'_>>,
    ) {
        let cull_bbox = clip_path
            .map(|clip_path| clip_path.bbox)
            .unwrap_or(RectU16::new(0, 0, self.width, self.height));
        flatten::fill(
            self.level,
            path,
            transform,
            &mut self.line_buf,
            &mut self.flatten_ctx,
            cull_bbox,
        );

        self.generate_with_clip(aliasing_threshold, strip_storage, fill_rule, clip_path);
    }

    /// Generate the strips for a stroked path.
    pub fn generate_stroked_path(
        &mut self,
        path: impl IntoIterator<Item = PathEl>,
        stroke: &Stroke,
        transform: Affine,
        aliasing_threshold: Option<u8>,
        strip_storage: &mut StripStorage,
        clip_path: Option<PathDataRef<'_>>,
    ) {
        let cull_bbox = clip_path
            .map(|clip_path| clip_path.bbox)
            .unwrap_or(RectU16::new(0, 0, self.width, self.height));
        flatten::stroke(
            self.level,
            path,
            stroke,
            transform,
            &mut self.line_buf,
            &mut self.flatten_ctx,
            &mut self.stroke_ctx,
            cull_bbox,
        );
        self.generate_with_clip(aliasing_threshold, strip_storage, Fill::NonZero, clip_path);
    }

    fn generate_with_clip(
        &mut self,
        aliasing_threshold: Option<u8>,
        strip_storage: &mut StripStorage,
        fill_rule: Fill,
        clip_path: Option<PathDataRef<'_>>,
    ) {
        self.tiles
            .make_tiles_analytic_aa(self.level, &self.line_buf, self.width, self.height);

        self.tiles.sort_tiles();

        let level = self.level;
        let tiles = &self.tiles;
        let line_buf = &self.line_buf;
        render_with_clip(
            level,
            &mut self.temp_storage,
            strip_storage,
            clip_path,
            |strips, alphas| {
                strip::render(
                    level,
                    tiles,
                    strips,
                    alphas,
                    fill_rule,
                    aliasing_threshold,
                    line_buf,
                );
            },
        );
    }

    /// Generate strips directly for a pixel-aligned rectangle.
    ///
    /// This bypasses the full path processing pipeline (flatten -> tiles -> strips)
    /// by directly creating strip coverage data for the rectangle.
    pub fn generate_filled_rect_fast(
        &mut self,
        rect: &Rect,
        strip_storage: &mut StripStorage,
        clip_path: Option<PathDataRef<'_>>,
    ) {
        let viewport = Rect::new(0.0, 0.0, self.width as f64, self.height as f64);
        let clip_bbox = clip_path
            .map(|clip| {
                // Clip bbox is always guaranteed to be within viewport bounds, so no need to
                // intersect again.
                Rect::new(
                    f64::from(clip.bbox.x0),
                    f64::from(clip.bbox.y0),
                    f64::from(clip.bbox.x1),
                    f64::from(clip.bbox.y1),
                )
            })
            .unwrap_or(viewport);
        let clamped = rect.abs().intersect(clip_bbox);

        let level = self.level;
        render_with_clip(
            level,
            &mut self.temp_storage,
            strip_storage,
            clip_path,
            |strips, alphas| {
                rect::render(level, clamped, strips, alphas);
            },
        );
    }

    /// Reset the strip generator.
    pub fn reset(&mut self) {
        self.line_buf.clear();
        self.tiles.reset();
        self.temp_storage.clear();
    }
}

/// Render strips via `render_fn` with optional clip intersection.
///
/// When `clip_path` is `Some`, strips are rendered into `temp_storage` first, then
/// intersected with the clip mask into `strip_storage`. Otherwise strips are rendered
/// directly into `strip_storage`.
fn render_with_clip(
    level: Level,
    temp_storage: &mut StripStorage,
    strip_storage: &mut StripStorage,
    clip_path: Option<PathDataRef<'_>>,
    render_fn: impl FnOnce(&mut Vec<Strip>, &mut Vec<u8>),
) {
    match strip_storage.generation_mode {
        GenerationMode::Replace => strip_storage.strips.clear(),
        GenerationMode::Append => {}
        GenerationMode::ReplaceAfter(n) => strip_storage.strips.truncate(n),
    }

    if let Some(clip_path) = clip_path {
        temp_storage.clear();

        render_fn(&mut temp_storage.strips, &mut temp_storage.alphas);

        let path_data = PathDataRef {
            strips: &temp_storage.strips,
            alphas: &temp_storage.alphas,
            bbox: RectU16::new(0, 0, u16::MAX, u16::MAX),
        };
        intersect(level, clip_path, path_data, strip_storage);
    } else {
        render_fn(&mut strip_storage.strips, &mut strip_storage.alphas);
    }
}

#[cfg(test)]
mod tests {
    use alloc::format;

    use crate::fearless_simd::Level;
    use crate::kurbo::{Affine, Rect, Shape};
    use crate::peniko::Fill;
    use crate::strip_generator::{StripGenerator, StripStorage};

    #[test]
    fn reset() {
        let mut generator = StripGenerator::new(100, 100, Level::baseline());
        let mut storage = StripStorage::default();
        let rect = Rect::new(0.0, 0.0, 100.0, 100.0);

        generator.generate_filled_path(
            rect.to_path(0.1),
            Fill::NonZero,
            Affine::IDENTITY,
            None,
            &mut storage,
            None,
        );

        assert!(!generator.line_buf.is_empty());
        assert!(!storage.is_empty());

        generator.reset();
        storage.clear();

        assert!(generator.line_buf.is_empty());
        assert!(storage.is_empty());
    }

    /// Assert that `generate_filled_rect_fast` produces the same strips as the
    /// path-based pipeline for the given rectangle.
    fn assert_rect_fast_eq_path(rect: Rect, test_name: &str) {
        let mut generator = StripGenerator::new(100, 100, Level::baseline());
        let mut storage_path = StripStorage::default();
        let mut storage_rect = StripStorage::default();

        generator.generate_filled_path(
            rect.to_path(0.1),
            Fill::NonZero,
            Affine::IDENTITY,
            None,
            &mut storage_path,
            None,
        );
        generator.reset();

        generator.generate_filled_rect_fast(&rect, &mut storage_rect, None);

        assert_eq!(
            storage_path.strips, storage_rect.strips,
            "{test_name}: strips mismatch",
        );
        assert_eq!(
            storage_path.alphas, storage_rect.alphas,
            "{test_name}: alphas mismatch",
        );
    }

    #[test]
    fn rect_small_single_tile() {
        assert_rect_fast_eq_path(Rect::new(1.0, 1.0, 3.0, 3.0), "small_single_tile");
    }

    #[test]
    fn rect_spanning_multiple_tiles_horizontally() {
        assert_rect_fast_eq_path(Rect::new(2.0, 1.0, 14.0, 3.0), "spanning_horizontal");
    }

    #[test]
    fn rect_spanning_multiple_tiles_vertically() {
        assert_rect_fast_eq_path(Rect::new(1.0, 2.0, 3.0, 14.0), "spanning_vertical");
    }

    #[test]
    fn rect_spanning_multiple_tiles_both_directions() {
        assert_rect_fast_eq_path(Rect::new(2.0, 2.0, 18.0, 18.0), "spanning_both");
    }

    #[test]
    fn rect_tile_aligned() {
        assert_rect_fast_eq_path(Rect::new(0.0, 0.0, 8.0, 8.0), "tile_aligned");
    }

    #[test]
    fn rect_one_pixel_wide() {
        assert_rect_fast_eq_path(Rect::new(5.0, 2.0, 6.0, 12.0), "one_pixel_wide");
    }

    #[test]
    fn rect_one_pixel_tall() {
        assert_rect_fast_eq_path(Rect::new(2.0, 5.0, 12.0, 6.0), "one_pixel_tall");
    }

    #[test]
    fn rect_fractional_within_single_tile() {
        let cases: &[(f64, f64, f64, f64)] = &[
            (0.25, 0.75, 2.5, 3.5),
            (1.2, 1.3, 1.8, 1.7),
            (0.1, 0.1, 3.9, 3.9),
            (2.5, 2.5, 2.6, 2.6),
            (0.01, 0.99, 3.99, 3.01),
        ];
        for (i, &(x0, y0, x1, y1)) in cases.iter().enumerate() {
            assert_rect_fast_eq_path(Rect::new(x0, y0, x1, y1), &format!("single_tile_{i}"));
        }
    }

    #[test]
    fn rect_fractional_multi_tile() {
        let cases: &[(f64, f64, f64, f64)] = &[
            (1.5, 2.3, 10.7, 8.9),
            (0.5, 0.5, 8.5, 8.5),
            (2.3, 5.1, 15.7, 5.9),
            (5.1, 2.3, 5.9, 15.7),
            (0.25, 0.25, 12.75, 12.75),
            (1.0 / 3.0, 2.0 / 3.0, 10.33, 8.67),
            (1.99, 2.01, 9.01, 7.99),
            (3.9, 3.9, 8.1, 8.1),
            (3.2, 6.3, 14.8, 6.7),
            (6.3, 3.2, 6.7, 14.8),
            (0.1, 0.9, 49.9, 49.1),
            (4.0, 2.7, 12.0, 9.3),
            (2.7, 4.0, 9.3, 12.0),
            (1.5, 1.2, 10.5, 2.8),
            (1.5, 2.5, 14.5, 18.5),
            (0.7, 0.3, 30.2, 25.8),
            (7.9, 7.9, 8.1, 8.1),
            (3.5, 0.5, 4.5, 0.9),
            (0.01, 0.01, 99.99, 99.99),
            (10.0, 10.0, 10.1, 10.1),
        ];
        for (i, &(x0, y0, x1, y1)) in cases.iter().enumerate() {
            assert_rect_fast_eq_path(Rect::new(x0, y0, x1, y1), &format!("multi_tile_{i}"));
        }
    }

    #[test]
    fn rect_fractional_exhaustive() {
        for xi in 0..100_u32 {
            for yi in 0..100_u32 {
                let dx = xi as f64 * 0.01;
                let dy = yi as f64 * 0.01;
                let rect = Rect::new(dx, dy, 50.0 + dx, 50.0 + dy);
                assert_rect_fast_eq_path(rect, &format!("exhaustive_{dx}_{dy}"));
            }
        }
    }

    #[test]
    fn rect_inverted_both_axes() {
        assert_rect_fast_eq_path(Rect::new(18.0, 18.0, 2.0, 2.0), "inverted_both_axes");
    }
}

#[cfg(test)]
mod pdfcraft_tests {
    use super::*;
    use crate::clip::ClipContext;
    use crate::kurbo::Shape;

    /// Craft patch (image masks and the soft mask): what the strips of a path cover inside a clip.
    #[test]
    fn strips_cover_the_surface_only_where_the_path_meets_the_clip() {
        let mut generator = StripGenerator::new(100, 100, Level::baseline());
        let mut clip = ClipContext::new();
        // The clip is all but the top left quarter, so the bounds of both paths are within its own.
        let mut corner = Rect::new(0.0, 50.0, 100.0, 100.0).to_path(0.1);
        corner.extend(Rect::new(50.0, 0.0, 100.0, 50.0).to_path(0.1));
        clip.push_clip(
            &corner,
            &mut generator,
            Fill::NonZero,
            Affine::IDENTITY,
            None,
        );
        let mut covered = |rect: Rect| {
            let mut storage = StripStorage::default();
            generator.generate_filled_path(
                rect.to_path(0.1),
                Fill::NonZero,
                Affine::IDENTITY,
                None,
                &mut storage,
                clip.get(),
            );
            storage.covers_surface(100, 100)
        };
        assert!(!covered(Rect::new(10.0, 10.0, 40.0, 40.0)));
        // The last pixel of the path is in the clip, and shares its tile with others that are not.
        assert!(covered(Rect::new(10.0, 10.0, 51.0, 40.0)));
        assert!(!covered(Rect::new(10.0, 10.0, 50.0, 40.0)));
        assert!(covered(Rect::new(0.0, 0.0, 100.0, 100.0)));
        assert!(!covered(Rect::new(-50.0, 60.0, -10.0, 90.0)));
    }

    /// Craft patch (image masks and the soft mask): a 42 x 42 surface takes 11 x 11 tiles, which
    /// reach 2 pixels past it.
    #[test]
    fn strips_past_the_edge_of_the_surface_do_not_cover_it() {
        let mut generator = StripGenerator::new(42, 42, Level::baseline());
        let mut covered = |rect: Rect| {
            let mut storage = StripStorage::default();
            generator.generate_filled_path(
                rect.to_path(0.1),
                Fill::NonZero,
                Affine::IDENTITY,
                None,
                &mut storage,
                None,
            );
            assert!(!storage.is_empty(), "{rect}: the path has strips");
            storage.covers_surface(42, 42)
        };
        assert!(!covered(Rect::new(42.0, 10.0, 44.0, 30.0)));
        assert!(!covered(Rect::new(43.0, 10.0, 60.0, 30.0)));
        assert!(!covered(Rect::new(10.0, 42.0, 30.0, 60.0)));
        assert!(covered(Rect::new(41.0, 10.0, 60.0, 30.0)));
        assert!(covered(Rect::new(10.0, 41.0, 30.0, 60.0)));
    }

    /// Craft patch (image masks and the soft mask): a gap that is filled between two strips counts,
    /// also when no alpha does.
    #[test]
    fn a_filled_gap_covers_the_surface_up_to_its_edge() {
        let gap_after = |x| {
            let mut storage = StripStorage::default();
            storage.alphas.resize(16, 0);
            storage.strips.push(Strip::new(x, 8, 0, false));
            storage.strips.push(Strip::new(u16::MAX, 8, 16, true));
            storage
        };
        assert!(gap_after(36).covers_surface(42, 42));
        assert!(!gap_after(40).covers_surface(42, 42), "starts at 44");
        assert!(!gap_after(36).covers_surface(42, 8), "is below");
    }

    /// PdfCraft patch (2): room runs out a whole surface's coverage before the limit, so the path
    /// that would cross it is never generated; at the real limit, an index of `MAX_ALPHAS` would
    /// not fit a strip.
    #[test]
    fn strips_have_room_until_a_surface_short_of_the_limit() {
        let mut storage = StripStorage::default();
        assert!(storage.room_for_path_within(10, 10, 1_000));
        storage.alphas.resize(711, 0);
        assert!(
            storage.room_for_path_within(10, 10, 1_000),
            "a 10 x 10 surface takes 3 x 3 tiles: 711 + 2 * 144 < 1000"
        );
        storage.alphas.push(0);
        assert!(
            !storage.room_for_path_within(10, 10, 1_000),
            "712 + 288 reaches the limit"
        );
        assert!(
            storage.room_for_paths_within(1, 1, 2, 777)
                && !storage.room_for_paths_within(1, 1, 2, 776),
            "two paths on one pixel take two tiles each: 712 + 4 * 16 = 776"
        );
        assert!(
            storage.room_for_path_within(8192, 8192, usize::MAX),
            "a large page's surface fits, a larger limit held to a strip's index"
        );
        assert!(
            !storage.room_for_path_within(u16::MAX, u16::MAX, usize::MAX),
            "the largest surface is counted without overflow, and cannot be promised room"
        );
        assert!(
            Strip::new(0, 0, (MAX_ALPHAS - 1) as u32, true).fill_gap(),
            "the last index below the limit fits"
        );
    }
}
