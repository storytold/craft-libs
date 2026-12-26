// Portions adapted from pdfcer (https://github.com/KenM76/pdfcer).
// Copyright (c) 2026 Ken Mantle (KenM76). MIT License; the permission notice is in LICENSE-MIT.
//! One PDF page as an Enhanced Metafile of vector drawing calls (feature `emf`), for printing
//! through GDI: paths and glyph outlines become filled and stroked paths, images keep their
//! pixels, and clips become path clips. GDI has no transparency model, so a page that needs one
//! (translucent paint, a blend mode, a soft mask, a group with opacity, a pattern or shading)
//! is refused with [`Error::NeedsRaster`], and the caller draws that page as pixels. Overprint is
//! ignored, as the `raster` module ignores it.
//!
//! The picture is in points, y down, over the page's displayed box (`/UserUnit`, `/Rotate` and
//! the crop origin applied), as the `paths` module returns paths. [`Pictures`] opens a PDF once for
//! all its pages.

use craft_metafile::write::{Dash, Image as Bitmap, Op, Pen};
use hayro_interpret::font::Glyph;
use hayro_interpret::{
    BlendMode, ClipPath, Device, FillRule, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, LumaData, Paint, PathDrawMode, SoftMask,
    StrokeProps, TransformExt,
};
use kurbo::{Affine, BezPath, PathEl, Rect, Shape};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The longest page side and widest pen, in points, that the EMF writer's 32-bit fields hold.
const MAX_POINTS: f64 = 12_000_000.0;

/// Bounds on one page's picture.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The largest PDF read.
    pub max_input_bytes: usize,
    /// The most drawing operations in the picture.
    pub max_ops: usize,
    /// The most path elements over all paths.
    pub max_path_elements: usize,
    /// The most image pixels over all images.
    pub max_image_pixels: u64,
    /// The most clips in force at once, the page's own edge aside (each is a saved device context in
    /// the picture).
    pub max_clip_depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_input_bytes: 512 * 1024 * 1024,
            max_ops: 500_000,
            max_path_elements: 8_000_000,
            max_image_pixels: 100_000_000,
            max_clip_depth: 1024,
        }
    }
}

/// Why a page has no picture.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Open(#[from] crate::read::OpenError),
    #[error(transparent)]
    Interpret(#[from] crate::read::ExecutionError),
    #[error("PDF has no page at index {index}")]
    PageIndex { index: usize },
    #[error("the page's picture would exceed the configured limits")]
    OutputLimit,
    /// The interpreter left part of the page out (a content or decoding budget ran out, or a
    /// content stream could not be decoded), so neither a picture nor pixels would be complete.
    #[error("the page's content was cut short by the interpreter")]
    ContentTruncated,
    /// The settings' `cancelled` flag is set.
    #[error("drawing the page was cancelled")]
    Cancelled,
    #[error("the page has an empty or unusable size")]
    EmptyPage,
    /// The page uses something GDI cannot draw; draw it as pixels instead.
    #[error("the page needs raster printing: {0}")]
    NeedsRaster(&'static str),
}

/// A page's picture.
#[derive(Debug, Clone)]
pub struct PageEmf {
    /// The EMF file.
    pub bytes: Vec<u8>,
    /// The page's displayed size in points: the picture's size.
    pub size: (f64, f64),
}

/// A PDF opened to draw its pages as pictures.
pub struct Pictures {
    pdf: crate::syntax::Pdf,
    limits: Limits,
}

impl Pictures {
    /// Opens `bytes`.
    pub fn open(bytes: &[u8], limits: Limits) -> Result<Self, Error> {
        let options = crate::read::OpenOptions { max_input_bytes: limits.max_input_bytes, ..Default::default() };
        Ok(Self { pdf: crate::read::open_slice_with_options(bytes, None, &options)?, limits })
    }

    /// The number of pages.
    pub fn len(&self) -> usize {
        self.pdf.pages().len()
    }

    /// Whether the PDF has no pages.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Page `index` as an EMF whose description names `app` and `title`. `settings` decide what is
    /// drawn (layers, annotations, fonts), as they do for a page drawn as pixels.
    pub fn page(&self, index: usize, settings: &InterpreterSettings, app: &str, title: &str) -> Result<PageEmf, Error> {
        let cancelled = || settings.cancelled.as_ref().is_some_and(|c| c.load(Ordering::Relaxed));
        let page = self.pdf.pages().get(index).ok_or(Error::PageIndex { index })?;
        let (width, height) = page.render_dimensions();
        let size = (f64::from(width), f64::from(height));
        if !(size.0.is_finite() && size.1.is_finite() && size.0 > 0.0 && size.1 > 0.0) {
            return Err(Error::EmptyPage);
        }
        if size.0.max(size.1) > MAX_POINTS {
            return Err(Error::NeedsRaster("a page larger than a metafile can describe"));
        }
        if cancelled() {
            return Err(Error::Cancelled);
        }
        let cache = InterpreterCache::new();
        let initial = page.initial_transform(true).to_kurbo();
        let area = Rect::new(0.0, 0.0, size.0, size.1);
        let truncated = Arc::new(AtomicBool::new(false));
        let flag = truncated.clone();
        let host_sink = settings.warning_sink.clone();
        let settings = InterpreterSettings {
            warning_sink: Arc::new(move |warning| {
                if matches!(warning, hayro_interpret::InterpreterWarning::ContentTruncated) {
                    flag.store(true, Ordering::Relaxed);
                }
                host_sink(warning);
            }),
            ..settings.clone()
        };
        let mut context = hayro_interpret::Context::new(initial, area, &cache, self.pdf.xref(), settings);
        let mut device = Emitter::new(self.limits);
        // Nothing shows past the page's edge.
        device.push(Op::Clip { path: area.to_path(0.1), even_odd: false });
        crate::read::interpret_page(page, &mut context, &mut device)?;
        if cancelled() {
            return Err(Error::Cancelled);
        }
        // The page's clip and those still in force at the end are closed within the same budget as
        // the rest.
        for _ in 0..=device.clips {
            device.push(Op::Unclip);
        }
        // Once a limit is passed nothing more is recorded, so a refusal after it says nothing.
        if device.exceeded {
            return Err(Error::OutputLimit);
        }
        if truncated.load(Ordering::Relaxed) {
            return Err(Error::ContentTruncated);
        }
        if let Some(reason) = device.refused {
            return Err(Error::NeedsRaster(reason));
        }
        let emf = craft_metafile::write::emf(&device.ops, area, app, title).ok_or(Error::EmptyPage)?;
        if cancelled() {
            return Err(Error::Cancelled);
        }
        Ok(PageEmf { bytes: emf, size })
    }
}

/// The device the page is interpreted into: it collects operations, or the first reason the
/// page can't be drawn with them.
struct Emitter {
    limits: Limits,
    ops: Vec<Op>,
    elements: usize,
    pixels: u64,
    /// Clips pushed and not yet popped.
    clips: usize,
    refused: Option<&'static str>,
    exceeded: bool,
}

impl Emitter {
    fn new(limits: Limits) -> Self {
        Self { limits, ops: Vec::new(), elements: 0, pixels: 0, clips: 0, refused: None, exceeded: false }
    }

    fn stopped(&self) -> bool {
        self.refused.is_some() || self.exceeded
    }

    fn refuse(&mut self, reason: &'static str) {
        self.refused.get_or_insert(reason);
    }

    fn push(&mut self, op: Op) {
        if self.stopped() {
            return;
        }
        let elements = match &op {
            Op::Fill { path, .. } | Op::Stroke { path, .. } | Op::Clip { path, .. } => path.elements().len(),
            Op::Image { .. } | Op::Unclip => 0,
        };
        self.elements = self.elements.saturating_add(elements);
        if self.ops.len() >= self.limits.max_ops || self.elements > self.limits.max_path_elements {
            self.exceeded = true;
            return;
        }
        self.ops.push(op);
    }

    /// The opaque colour of `paint`; refuses patterns and translucent colours.
    fn colour(&mut self, paint: &Paint<'_>) -> Option<[u8; 3]> {
        match paint {
            Paint::Color(c) => {
                let [r, g, b, a] = c.to_rgba().to_rgba8();
                if a == 255 {
                    Some([r, g, b])
                } else {
                    self.refuse("translucent paint");
                    None
                }
            }
            Paint::Pattern(_) => {
                self.refuse("a pattern or shading");
                None
            }
        }
    }

    fn fill(&mut self, path: &BezPath, transform: Affine, paint: &Paint<'_>, rule: FillRule) {
        if let Some(rgb) = self.colour(paint) {
            self.push(Op::Fill { path: transform * path.clone(), even_odd: matches!(rule, FillRule::EvenOdd), rgb });
        }
    }

    fn stroke(&mut self, path: &BezPath, transform: Affine, paint: &Paint<'_>, props: &StrokeProps) {
        let Some(rgb) = self.colour(paint) else { return };
        if !pen_is_finite(props) {
            return self.refuse("a stroke with a width, miter limit or dash that is not a number");
        }
        match uniform_scale(transform) {
            Some(scale) => {
                let dash = dash(props, scale);
                // A pattern a pen can't draw would be cut into dashes by the writer, past this
                // page's path budget.
                if dash.as_ref().is_some_and(|d| d.pattern.iter().any(|v| *v > 0.0) && !d.emf_pen_draws()) {
                    return self.refuse("a dash pattern a pen cannot draw");
                }
                let width = f64::from(props.line_width) * scale;
                if width > MAX_POINTS {
                    return self.refuse("a stroke wider than a pen can be");
                }
                // A pen holds a whole-number miter limit; a fractional one would be rounded and could
                // bevel a corner the page keeps. That stroke is filled as its outline instead, which
                // a dash pattern would cut without bound.
                if width > 0.0 && !miter_limit_fits_pen(props) {
                    if props.dash_array.is_empty() {
                        return self.fill_outline(path, transform, props, rgb);
                    }
                    return self.refuse("a dashed stroke with a miter limit a pen cannot hold");
                }
                self.push(Op::Stroke { path: transform * path.clone(), pen: pen(rgb, props, width, dash) });
            }
            // A pen is round in the picture's space; under a squashed or skewed transform the
            // stroke's outline is filled instead. Dashing that outline has no bound on the number of
            // dashes, so a dashed stroke is handed back.
            None if !props.dash_array.is_empty() => self.refuse("a dashed stroke under a squashed or skewed transform"),
            // A zero-width line is the thinnest line the printer draws, whatever the transform;
            // its outline would have no area.
            None if props.line_width == 0.0 => self.push(Op::Stroke { path: transform * path.clone(), pen: pen(rgb, props, 0.0, None) }),
            None => self.fill_outline(path, transform, props, rgb),
        }
    }

    fn fill_outline(&mut self, path: &BezPath, transform: Affine, props: &StrokeProps, rgb: [u8; 3]) {
        let outline = kurbo::stroke(path.iter(), &stroke_style(props), &kurbo::StrokeOpts::default(), 0.01);
        self.push(Op::Fill { path: transform * outline, even_odd: false, rgb });
    }

    fn image(&mut self, image: Image<'_, '_>, transform: Affine) {
        // The pixels are counted before they are copied, so an image past the budget is never built.
        let left = self.limits.max_image_pixels.saturating_sub(self.pixels);
        let fits = |width: u32, height: u32| u64::from(width) * u64::from(height) <= left;
        let mut over = false;
        let mut mask_off_grid = false;
        let mut interpolated = false;
        let mut decoded: Option<(Bitmap, (f32, f32))> = None;
        match image {
            Image::Raster(raster) => raster.with_rgba(
                |data, alpha| {
                    let (width, height, factors) = (data.width(), data.height(), data.scale_factors());
                    if !fits(width, height) {
                        over = true;
                    } else if data.interpolate() {
                        interpolated = true;
                    } else if alpha.as_ref().is_some_and(|a| !mask_fits_grid(a, width, height)) {
                        mask_off_grid = true;
                    } else {
                        decoded = rgba(&data, alpha.as_ref()).map(|rgba| (Bitmap { width, height, rgba }, factors));
                    }
                },
                None,
            ),
            Image::Stencil(stencil) => {
                let mut paint_rgb = None;
                stencil.with_stencil(
                    |luma, paint| {
                        paint_rgb = Some(match paint {
                            Paint::Color(c) => Ok(c.to_rgba().to_rgba8()),
                            Paint::Pattern(_) => Err(()),
                        });
                        if !fits(luma.width, luma.height) {
                            over = true;
                        } else if luma.interpolate {
                            interpolated = true;
                        } else if let Some(Ok([r, g, b, 255])) = paint_rgb {
                            decoded = stencil_rgba(&luma, [r, g, b])
                                .map(|rgba| (Bitmap { width: luma.width, height: luma.height, rgba }, luma.scale_factors));
                        }
                    },
                    None,
                );
                // A stencil past the budget is the limit, whatever paints it.
                match paint_rgb {
                    _ if over => {}
                    Some(Err(())) => return self.refuse("a pattern or shading"),
                    Some(Ok([.., a])) if a != 255 => return self.refuse("translucent paint"),
                    _ => {}
                }
            }
        }
        if over {
            self.exceeded = true;
            return;
        }
        if interpolated {
            return self.refuse("an image to be interpolated");
        }
        if mask_off_grid {
            return self.refuse("a mask whose samples do not line up with its image's pixels");
        }
        let Some((bitmap, (sx, sy))) = decoded else {
            return self.refuse("an image that could not be decoded");
        };
        self.pixels = self.pixels.saturating_add(u64::from(bitmap.width) * u64::from(bitmap.height));
        let xf = transform * Affine::scale_non_uniform(f64::from(sx), f64::from(sy));
        self.push(Op::Image { image: Arc::new(bitmap), xf, opacity: 1.0 });
    }
}

/// Straight-alpha RGBA of a stencil painted `rgb`; `None` when its samples don't fill it.
fn stencil_rgba(luma: &LumaData, [r, g, b]: [u8; 3]) -> Option<Vec<u8>> {
    let count = (luma.width as usize).checked_mul(luma.height as usize)?;
    Some(luma.data.get(..count)?.iter().flat_map(|&a| [r, g, b, a]).collect())
}

/// Whether giving each image pixel the mask sample over it draws the mask as it is: every sample
/// covers whole pixels, and is not to be blended with its neighbours.
fn mask_fits_grid(mask: &LumaData, width: u32, height: u32) -> bool {
    !mask.interpolate && width.is_multiple_of(mask.width) && height.is_multiple_of(mask.height)
}

/// The path clipped to for `clip`. The writer sets no clip for a path without a line or curve,
/// which should hide everything: that one becomes a square off the page.
fn clip_outline(clip: &BezPath) -> BezPath {
    let draws = clip.elements().iter().any(|e| !matches!(e, PathEl::MoveTo(_) | PathEl::ClosePath));
    if draws { clip.clone() } else { Rect::new(-2.0, -2.0, -1.0, -1.0).to_path(0.1) }
}

/// Straight-alpha RGBA of an image and its alpha (stretched to the image's size when it is
/// coarser); `None` when the samples of either don't fill it.
fn rgba(data: &hayro_interpret::ImageData, alpha: Option<&LumaData>) -> Option<Vec<u8>> {
    let (width, height) = (data.width() as usize, data.height() as usize);
    let count = width.checked_mul(height)?;
    let mut out = Vec::with_capacity(count.checked_mul(4)?);
    match data {
        hayro_interpret::ImageData::Rgb(rgb) => {
            for px in rgb.data.get(..count.checked_mul(3)?)?.as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        hayro_interpret::ImageData::Luma(luma) => {
            for &v in luma.data.get(..count)? {
                out.extend_from_slice(&[v, v, v, 255]);
            }
        }
    }
    if let Some(alpha) = alpha {
        let (aw, ah) = (alpha.width as usize, alpha.height as usize);
        if aw == 0 || ah == 0 || alpha.data.len() < aw.checked_mul(ah)? {
            return None;
        }
        for (i, px) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = ((i % width) as u64, (i / width) as u64);
            let (aw64, ah64) = (aw as u64, ah as u64);
            let at = (y * ah64 / height.max(1) as u64) * aw64 + x * aw64 / width.max(1) as u64;
            px[3] = usize::try_from(at).ok().and_then(|at| alpha.data.get(at)).copied().unwrap_or(255);
        }
    }
    Some(out)
}

/// The scale of a transform that scales both axes alike (turns and mirrors allowed); `None` for
/// one that squashes or skews.
fn uniform_scale(t: Affine) -> Option<f64> {
    let [a, b, c, d, ..] = t.as_coeffs();
    let (x, y) = ((a * a + b * b).sqrt(), (c * c + d * d).sqrt());
    let square = (a * c + b * d).abs() <= 1e-6 * x * y;
    (x.is_finite() && x > 0.0 && (x - y).abs() <= 1e-3 * x && square).then_some(x)
}

/// Whether the stroke's width, miter limit and dash pattern are all finite and none negative.
fn pen_is_finite(props: &StrokeProps) -> bool {
    let ok = |v: f32| v.is_finite() && v >= 0.0;
    ok(props.line_width) && ok(props.miter_limit) && props.dash_offset.is_finite() && props.dash_array.iter().all(|v| ok(*v))
}

/// Whether a pen draws this stroke's join as the page does: only a miter join depends on the limit,
/// and a pen holds it as a whole number from 1 to 1000.
fn miter_limit_fits_pen(props: &StrokeProps) -> bool {
    props.line_join != kurbo::Join::Miter || (props.miter_limit.fract() == 0.0 && (1.0..=1000.0).contains(&props.miter_limit))
}

fn pen(rgb: [u8; 3], props: &StrokeProps, width: f64, dash: Option<Dash>) -> Pen {
    Pen { rgb, width, cap: cap(props.line_cap), join: join(props.line_join), miter: f64::from(props.miter_limit), dash }
}

fn dash(props: &StrokeProps, scale: f64) -> Option<Dash> {
    (!props.dash_array.is_empty())
        .then(|| Dash { pattern: props.dash_array.iter().map(|v| f64::from(*v) * scale).collect(), offset: f64::from(props.dash_offset) * scale })
}

fn cap(c: kurbo::Cap) -> craft_metafile::Cap {
    match c {
        kurbo::Cap::Butt => craft_metafile::Cap::Flat,
        kurbo::Cap::Round => craft_metafile::Cap::Round,
        kurbo::Cap::Square => craft_metafile::Cap::Square,
    }
}

fn join(j: kurbo::Join) -> craft_metafile::Join {
    match j {
        kurbo::Join::Bevel => craft_metafile::Join::Bevel,
        kurbo::Join::Miter => craft_metafile::Join::Miter,
        kurbo::Join::Round => craft_metafile::Join::Round,
    }
}

fn stroke_style(props: &StrokeProps) -> kurbo::Stroke {
    let style = kurbo::Stroke::new(f64::from(props.line_width))
        .with_caps(props.line_cap)
        .with_join(props.line_join)
        .with_miter_limit(f64::from(props.miter_limit));
    if props.dash_array.is_empty() { style } else { style.with_dashes(f64::from(props.dash_offset), props.dash_array.iter().map(|v| f64::from(*v))) }
}

impl<'a> Device<'a> for Emitter {
    fn set_soft_mask(&mut self, mask: Option<SoftMask<'a>>) {
        if mask.is_some() {
            self.refuse("a soft mask");
        }
    }

    fn set_blend_mode(&mut self, blend_mode: BlendMode) {
        if blend_mode != BlendMode::Normal {
            self.refuse("a blend mode");
        }
    }

    fn set_knockout(&mut self) {
        self.refuse("a knockout group");
    }

    fn draw_path(&mut self, path: &BezPath, transform: Affine, paint: &Paint<'a>, draw_mode: &PathDrawMode) {
        if self.stopped() {
            return;
        }
        match draw_mode {
            PathDrawMode::Fill(rule) => self.fill(path, transform, paint, *rule),
            PathDrawMode::Stroke(props) => self.stroke(path, transform, paint, props),
        }
    }

    fn push_clip_path(&mut self, clip_path: &ClipPath) {
        if self.stopped() {
            return;
        }
        if self.clips >= self.limits.max_clip_depth {
            self.exceeded = true;
            return;
        }
        self.clips = self.clips.saturating_add(1);
        self.push(Op::Clip { path: clip_outline(&clip_path.path), even_odd: matches!(clip_path.fill, FillRule::EvenOdd) });
    }

    fn push_transparency_group(&mut self, opacity: f32, mask: Option<SoftMask<'a>>, blend_mode: BlendMode) {
        if opacity < 1.0 || mask.is_some() || blend_mode != BlendMode::Normal {
            self.refuse("a transparency group");
        }
    }

    fn draw_glyph(&mut self, glyph: &Glyph<'a>, transform: Affine, glyph_transform: Affine, paint: &Paint<'a>, draw_mode: &GlyphDrawMode) {
        if self.stopped() {
            return;
        }
        match (glyph, draw_mode) {
            (_, GlyphDrawMode::Clip | GlyphDrawMode::Invisible) => {}
            (Glyph::Type3(g), _) => g.interpret(self, transform, glyph_transform, paint),
            (Glyph::Outline(g), GlyphDrawMode::Fill) => self.fill(&g.outline(), transform * glyph_transform, paint, FillRule::NonZero),
            (Glyph::Outline(g), GlyphDrawMode::Stroke(props)) => self.stroke(&(glyph_transform * g.outline()), transform, paint, props),
        }
    }

    fn draw_image(&mut self, image: Image<'a, '_>, transform: Affine) {
        if !self.stopped() {
            self.image(image, transform);
        }
    }

    fn pop_clip_path(&mut self) {
        if self.clips > 0 {
            self.clips -= 1;
            self.push(Op::Unclip);
        }
    }

    fn pop_transparency_group(&mut self) {}
}

#[cfg(test)]
mod tests;
