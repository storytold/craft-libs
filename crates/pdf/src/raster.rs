// Portions adapted from pdfcer (https://github.com/KenM76/pdfcer).
// Copyright (c) 2026 Ken Mantle (KenM76). MIT License; the permission notice is in LICENSE-MIT.
//! Bounded, premultiplied RGBA8 raster output, with explicit viewport and background.

use crate::{
    interpret::{InterpreterSettings, InterpreterWarning},
    syntax::page::Page,
};
pub use hayro::{ColorReplacement, RenderCache};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

/// Hard bounds on output allocation. These do not bound every backend scratch allocation.
pub const MAX_SIDE: u32 = 8192;
/// Largest output area in pixels. Together with [`MAX_SIDE`] it bounds the output buffer.
pub const MAX_PIXELS: u64 = 64_000_000;

/// Geometry and colour options for one render.
///
/// Build it from [`Options::default`] with struct-update syntax
/// (`Options { scale, ..Default::default() }`). Fields are added over time, and a literal that
/// names every field stops compiling when one is: adding `hard_edges` broke such literals.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Device pixels per page unit (x, y). Both must be finite and above 0.
    pub scale: [f32; 2],
    /// Explicit device-pixel viewport. When absent the scaled page size is floored, with
    /// at least one pixel per side. Callers that need edge coverage can supply a rounded-up size.
    pub size: Option<[u32; 2]>,
    /// Top-left viewport origin in device pixels of the scaled page.
    pub offset: [f32; 2],
    /// Straight-alpha sRGB bytes; output pixels are always premultiplied.
    pub background: [u8; 4],
    /// Generic solid-colour mapping; reading presets and print bypass policy belong to callers.
    /// It also maps a plate's gray film (`InterpreterSettings::plate`), so a plate render that
    /// must keep its tints leaves it `None`. Knockout clears are never mapped.
    pub color_replacement: Option<ColorReplacement>,
    /// Maximum coverage (alpha) values the rasterizer keeps for the page; paths past it are
    /// omitted while preserving what already fitted, and `Diagnostics::content_truncated` is set
    /// alongside `InterpreterWarning::ContentTruncated`. `None` keeps up to `2^31` values.
    pub max_coverage: Option<usize>,
    /// Paint invisible text (rendering modes 3 and 7, such as an OCR layer) in this opaque sRGB
    /// colour, for a view that shows where it lies; `None` paints none, as the standard says.
    /// The colour wins over the text's own colours and over `color_replacement`; see
    /// `hayro::RenderSettings::invisible_text` for the full rule. Display only: a print or plate
    /// render leaves it `None`, since it paints RGB that is not in the document.
    pub invisible_text: Option<[u8; 3]>,
    /// Draw fills, strokes, glyph outlines and clips with hard edges, each pixel covered or not,
    /// instead of anti-aliased. Anti-aliased shapes that meet partway across a pixel each cover
    /// part of it, so the background shows through the join. With hard edges, where two shapes
    /// share an edge and together cover a pixel, at least one of them draws it, wherever the edge
    /// falls in the pixel: a pixel counts as covered from about half its area, and the rasterizer
    /// rounds coverage to nearest, so the two coverages of a split pixel cannot both fall short.
    /// That holds for two shapes only (see the junction note below).
    /// Images and soft masks are drawn as before. [`render_supersampled_into`] sets it.
    ///
    /// Edges are rounded to whole pixels, so thin shapes change width: a hairline centred on a
    /// pixel boundary covers half of two pixels and is drawn two pixels wide, and a fill narrower
    /// than half a pixel can vanish. [`render_supersampled_into`] rounds widths to a fine pixel
    /// instead (see there for what it still changes).
    ///
    /// Where three or more shapes meet inside one pixel, each can cover less than half of it,
    /// and then none draws it: four boxes meeting at a pixel's centre leave that pixel showing
    /// the background. [`render_supersampled_into`] makes such holes smaller, but the hole grows
    /// with the number of shapes that meet (see there), so it is no guarantee that a junction is
    /// invisible.
    pub hard_edges: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            scale: [1.0, 1.0],
            size: None,
            offset: [0.0, 0.0],
            background: [0; 4],
            color_replacement: None,
            max_coverage: None,
            hard_edges: false,
            invisible_text: None,
        }
    }
}

/// Warnings the backend reported during a render.
///
/// They describe the content this render drew, not every resource on the page. A form or image
/// XObject placed wholly outside the area the render can show (its viewport, so a `size` and
/// `offset` tile as well, narrowed by the clips in force) is skipped before it is decoded, and
/// what it would have reported is missing: an undecodable image off the tile or clipped away
/// does not set `image_decode_failed`, and a skipped form's content cannot set
/// `content_truncated`. A render is therefore not a preflight of the page. No [`Options`]
/// field turns the skip off. Nothing is skipped while `InterpreterSettings::ink_sink` is set,
/// since the ink report lists what the page uses whether it shows or not, so a render with an
/// ink sink (one that ignores the inks will do) decodes every form and image the content
/// invokes with `Do`; a caller can also walk the page through [`crate::interpret`] with a
/// device that keeps `Device::culls_outside_view` at its default, `false`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Diagnostics {
    /// An image could not be decoded and is missing from the output.
    pub image_decode_failed: bool,
    /// Reserved by the backend, which currently does not emit this warning.
    pub unsupported_font: bool,
    /// The backend reported omitted, failed, or budget-limited content.
    pub content_truncated: bool,
}

impl Diagnostics {
    /// `true` when no warning was reported.
    pub fn is_empty(self) -> bool {
        !self.image_decode_failed && !self.unsupported_font && !self.content_truncated
    }
}

/// Why a render failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("PDF page has an empty or non-finite crop box")]
    #[allow(missing_docs)]
    InvalidPage,
    #[error("PDF raster scale or viewport offset is invalid")]
    #[allow(missing_docs)]
    InvalidOptions,
    #[error("PDF raster exceeds the output size limit")]
    #[allow(missing_docs)]
    OutputLimit,
    #[error("PDF raster buffer length does not match its dimensions")]
    #[allow(missing_docs)]
    BufferLength,
    #[error("PDF raster buffer could not be allocated")]
    #[allow(missing_docs)]
    Allocation,
    #[error("PDF rendering was cancelled")]
    #[allow(missing_docs)]
    Cancelled,
    /// After this error callers must discard the document parser and render cache.
    #[error("PDF renderer failed internally")]
    BackendPanic,
}

/// Validate geometry before converting sizes or allocating. A zero-size output is rejected.
pub fn dimensions(page: &Page<'_>, options: &Options) -> Result<[u32; 2], Error> {
    let (w, h) = page.render_dimensions();
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return Err(Error::InvalidPage);
    }
    if options.scale.iter().any(|s| !s.is_finite() || *s <= 0.0) || options.offset.iter().any(|s| !s.is_finite()) {
        return Err(Error::InvalidOptions);
    }
    let size = if let Some(size) = options.size {
        size
    } else {
        let scaled = [w * options.scale[0], h * options.scale[1]];
        if scaled.iter().any(|s| !s.is_finite() || *s > MAX_SIDE as f32) {
            return Err(Error::OutputLimit);
        }
        [scaled[0].floor().max(1.0) as u32, scaled[1].floor().max(1.0) as u32]
    };
    if size.iter().any(|s| *s == 0 || *s > MAX_SIDE) || u64::from(size[0]) * u64::from(size[1]) > MAX_PIXELS {
        return Err(Error::OutputLimit);
    }
    Ok(size)
}

/// Render directly into a caller-owned buffer. The buffer must be discarded after any error.
/// Settings preserve caller fonts, annotation policy, OCG identities, cancellation and warning
/// callbacks. Diagnostics report only warnings the backend actually emits, not all fidelity loss.
pub fn render_into<'a>(
    page: &'a Page<'a>,
    cache: &RenderCache<'a>,
    settings: &InterpreterSettings,
    options: &Options,
    buffer: &mut [u8],
) -> Result<Diagnostics, Error> {
    render_scaled_into(page, cache, settings, options, 1, buffer)
}

/// [`render_into`] for a raster `output_pixel` times the size of the one the caller keeps, so the
/// thinnest-stroke floor is one kept pixel.
fn render_scaled_into<'a>(
    page: &'a Page<'a>,
    cache: &RenderCache<'a>,
    settings: &InterpreterSettings,
    options: &Options,
    output_pixel: u32,
    buffer: &mut [u8],
) -> Result<Diagnostics, Error> {
    let [width, height] = dimensions(page, options)?;
    let expected = u64::from(width) * u64::from(height) * 4;
    if u64::try_from(buffer.len()).ok() != Some(expected) {
        return Err(Error::BufferLength);
    }
    let cancelled = || settings.cancelled.as_ref().is_some_and(|c| c.load(Ordering::Relaxed));
    if cancelled() {
        return Err(Error::Cancelled);
    }
    let warnings = Arc::new(AtomicU8::new(0));
    let sink = warnings.clone();
    let original = settings.warning_sink.clone();
    let settings = InterpreterSettings {
        warning_sink: Arc::new(move |warning| {
            let bit = match warning {
                InterpreterWarning::ImageDecodeFailure => 1,
                InterpreterWarning::UnsupportedFont => 2,
                InterpreterWarning::ContentTruncated => 4,
            };
            sink.fetch_or(bit, Ordering::Relaxed);
            original(warning);
        }),
        ..settings.clone()
    };
    let rs = hayro::RenderSettings {
        color_replacement: options.color_replacement,
        max_coverage: options.max_coverage,
        invisible_text: options.invisible_text,
        hard_edges: options.hard_edges,
        output_pixel: output_pixel as f32,
        x_scale: options.scale[0],
        y_scale: options.scale[1],
        width: Some(width as u16),
        height: Some(height as u16),
        x_offset: options.offset[0],
        y_offset: options.offset[1],
        bg_color: hayro::vello_cpu::color::AlphaColor::from_rgba8(
            options.background[0],
            options.background[1],
            options.background[2],
            options.background[3],
        ),
    };
    catch_unwind(AssertUnwindSafe(|| hayro::render_into(page, cache, &settings, &rs, buffer))).map_err(|_| Error::BackendPanic)?;
    if cancelled() {
        return Err(Error::Cancelled);
    }
    let bits = warnings.load(Ordering::Relaxed);
    Ok(Diagnostics { image_decode_failed: bits & 1 != 0, unsupported_font: bits & 2 != 0, content_truncated: bits & 4 != 0 })
}

/// Largest supersampling factor [`render_supersampled_into`] accepts.
pub const MAX_SUPERSAMPLE: u32 = 8;

/// [`render_into`] with smooth edges and no seams where shapes meet: the page is drawn with
/// [`Options::hard_edges`] at `factor`× the resolution, and each output pixel is the mean of
/// its `factor × factor` block. The mean of premultiplied samples is the coverage-weighted mix,
/// so an edge is as smooth as `factor` allows while shapes that share an edge still tile.
/// Where three or more shapes meet, fine pixels can be left uncovered (see
/// [`Options::hard_edges`]), so a junction can still show. This is not bounded in general: one
/// four-box junction leaves one fine pixel in the tests, `1 / factor²` of an output pixel, but
/// that fixture is an example. The hole grows with the number of shapes that meet: a fine pixel
/// is covered only if one shape covers half of it, which a wedge of a fan of `n` shapes sharing
/// a vertex does only from about `n / 2π` fine pixels out, so everything nearer is left
/// uncovered (a 60-slice pie leaves a hole about ten fine pixels in radius at its centre). Several
/// junctions inside one output pixel can also each leave a hole.
///
/// Supersampling rounds widths to a fine pixel, so it does not keep thin shapes at their exact
/// width: a stroke thinner than the stroke floor is widened to it, and that floor is set in
/// output pixels (about one), not fine ones, and a fill narrower than half a fine pixel, under
/// `1 / (2 × factor)` of an output pixel, is still dropped.
///
/// `factor` is 1 to [`MAX_SUPERSAMPLE`]; 1 renders hard-edged at the output size. The fine raster
/// must itself fit [`MAX_SIDE`] and [`MAX_PIXELS`], or the render fails with
/// [`Error::OutputLimit`]: render a large page in tiles (`size` and `offset`). It is allocated
/// for the call, `factor²` times the output, and failing that is [`Error::Allocation`].
/// `max_coverage` counts the fine raster's coverage values. Fails as [`render_into`] does
/// otherwise, with [`Error::InvalidOptions`] for a `factor` out of range, and also for a finite
/// `scale` or `offset` whose product with `factor` is not finite as an `f32` (`render_into`
/// accepts such values with an explicit `size`).
pub fn render_supersampled_into<'a>(
    page: &'a Page<'a>,
    cache: &RenderCache<'a>,
    settings: &InterpreterSettings,
    options: &Options,
    factor: u32,
    buffer: &mut [u8],
) -> Result<Diagnostics, Error> {
    if !(1..=MAX_SUPERSAMPLE).contains(&factor) {
        return Err(Error::InvalidOptions);
    }
    let [width, height] = dimensions(page, options)?;
    if u64::try_from(buffer.len()).ok() != Some(u64::from(width) * u64::from(height) * 4) {
        return Err(Error::BufferLength);
    }
    let hard = Options { hard_edges: true, ..*options };
    if factor == 1 {
        return render_into(page, cache, settings, &hard, buffer);
    }
    let k = factor as f32;
    let (Some(fine_width), Some(fine_height)) = (width.checked_mul(factor), height.checked_mul(factor)) else {
        return Err(Error::OutputLimit);
    };
    let fine = Options { scale: options.scale.map(|s| s * k), size: Some([fine_width, fine_height]), offset: options.offset.map(|o| o * k), ..hard };
    dimensions(page, &fine)?;
    let len = usize::try_from(u64::from(fine_width) * u64::from(fine_height) * 4).map_err(|_| Error::OutputLimit)?;
    let mut samples = Vec::new();
    samples.try_reserve_exact(len).map_err(|_| Error::Allocation)?;
    samples.resize(len, 0u8);
    let diagnostics = render_scaled_into(page, cache, settings, &fine, factor, &mut samples)?;
    box_average(&samples, factor as usize, width as usize, buffer);
    Ok(diagnostics)
}

/// Each `k × k` block of `fine`, an RGBA8 raster `k` times as large as `out` on both axes whose
/// rows are `width × k` pixels, averaged into its pixel of `out`.
fn box_average(fine: &[u8], k: usize, width: usize, out: &mut [u8]) {
    let fine_row = width.saturating_mul(k).saturating_mul(4);
    let block_row = k.saturating_mul(4);
    let area = k.saturating_mul(k).max(1);
    // At most `MAX_SIDE` entries: `width` is an output width.
    let mut sums = vec![[0usize; 4]; width];
    for (oy, row) in out.chunks_exact_mut(width.saturating_mul(4).max(1)).enumerate() {
        sums.fill([0; 4]);
        let rows = fine.chunks_exact(fine_row.max(1)).skip(oy.saturating_mul(k)).take(k);
        for fine_line in rows {
            for (sum, block) in sums.iter_mut().zip(fine_line.chunks_exact(block_row.max(1))) {
                for sample in block.as_chunks::<4>().0 {
                    for (acc, v) in sum.iter_mut().zip(sample) {
                        *acc = acc.saturating_add(usize::from(*v));
                    }
                }
            }
        }
        for (px, sum) in row.as_chunks_mut::<4>().0.iter_mut().zip(&sums) {
            for (dst, acc) in px.iter_mut().zip(*sum) {
                // A mean of bytes, rounded, is at most 255.
                *dst = u8::try_from(acc.saturating_add(area / 2) / area).unwrap_or(u8::MAX);
            }
        }
    }
}

/// Pixel-word aligned premultiplied RGBA8 output; no GUI or image encoding dependency.
#[derive(Debug)]
pub struct Raster {
    /// Width in device pixels.
    pub width: u32,
    /// Height in device pixels.
    pub height: u32,
    words: Vec<u32>,
    /// Warnings reported while rendering.
    pub diagnostics: Diagnostics,
}
impl Raster {
    /// The pixels as RGBA8 bytes, row by row, `width * height * 4` long.
    pub fn bytes(&self) -> &[u8] {
        bytemuck::cast_slice(&self.words)
    }
    /// Consumes the raster and returns the pixels as one `u32` per pixel (the RGBA8 bytes in memory
    /// order).
    pub fn into_words(self) -> Vec<u32> {
        self.words
    }
}

/// Renders `page` into a newly allocated raster.
///
/// Fails with the same errors as [`render_into`] except [`Error::BufferLength`].
pub fn render<'a>(page: &'a Page<'a>, cache: &RenderCache<'a>, settings: &InterpreterSettings, options: &Options) -> Result<Raster, Error> {
    let [width, height] = dimensions(page, options)?;
    let count = usize::try_from(u64::from(width) * u64::from(height)).map_err(|_| Error::OutputLimit)?;
    let mut words = Vec::new();
    words.try_reserve_exact(count).map_err(|_| Error::Allocation)?;
    words.resize(count, 0u32);
    let diagnostics = render_into(page, cache, settings, options, bytemuck::cast_slice_mut(&mut words))?;
    Ok(Raster { width, height, words, diagnostics })
}
