// Portions adapted from pdfcer (https://github.com/KenM76/pdfcer).
// Copyright (c) 2026 Ken Mantle (KenM76). MIT License; the permission notice is in LICENSE-MIT.
//! An estimate, meant to err high, of how much SVG text hayro-svg writes for a page, without writing it.

use super::Error;
use crate::interpret::font::Glyph;
use crate::interpret::pattern::Pattern;
use crate::interpret::{
    BlendMode, CacheKey, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask,
    StrokeProps, TransformExt, interpret_page,
};
use crate::syntax::object::Stream;
use crate::syntax::object::dict::keys::{HEIGHT, MASK, SMASK, WIDTH};
use crate::syntax::page::Page;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The most SVG one pixel of an image or shading raster becomes: a PNG of 4-byte pixels with
/// each row's filter byte is at most 5 bytes a pixel and base64 makes 4 of every 3, and an image
/// whose soft mask has another size also writes the mask as a PNG.
pub(super) const PIXEL_BYTES: u64 = 8;

/// What every SVG document spends before its first draw: the root element, its namespaces and
/// sizes, and the background.
pub(super) const DOCUMENT_BYTES: u64 = 1024;

/// How many bytes `v` takes written as an `f32`, as hayro-svg writes a coordinate.
fn f32_len(v: f64) -> u64 {
    struct Len(u64);
    impl std::fmt::Write for Len {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            self.0 += s.len() as u64;
            Ok(())
        }
    }
    let mut n = Len(0);
    let _ = write!(n, "{}", v as f32);
    n.0
}

/// The bytes of `path`'s `d` attribute: each command letter, each coordinate as written, and the
/// separators between a command's coordinates.
fn path_bytes(path: &kurbo::BezPath) -> u64 {
    // hayro-svg writes a space between one command and the next.
    let mut total = (path.elements().len() as u64).saturating_sub(1);
    for el in path.elements() {
        let pts: &[kurbo::Point] = match el {
            kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) => &[*p],
            kurbo::PathEl::QuadTo(a, b) => &[*a, *b],
            kurbo::PathEl::CurveTo(a, b, c) => &[*a, *b, *c],
            kurbo::PathEl::ClosePath => &[],
        };
        let coords = pts.iter().fold(0u64, |n, p| n.saturating_add(f32_len(p.x)).saturating_add(f32_len(p.y)));
        total = total.saturating_add(1).saturating_add(coords).saturating_add(2 * pts.len() as u64);
    }
    total
}

/// The bytes of the `transform` attribute hayro-svg writes for `t`: counted as the longest form
/// (a `matrix`), and nothing for the identity it leaves out.
fn transform_bytes(t: kurbo::Affine) -> u64 {
    let c = t.as_coeffs();
    if c == [1.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
        return 0;
    }
    // ` transform="matrix(` + `)"`, six numbers and the five spaces between.
    c.iter().fold(25u64, |n, v| n.saturating_add(f32_len(*v)).saturating_add(1))
}

/// The extra bytes the stroke properties `s` write on a stroked draw: the width, miter limit,
/// dash offset, and every dash entry as hayro-svg writes them, and the attribute names.
fn stroke_bytes(s: &StrokeProps) -> u64 {
    let dashes = s.dash_array.iter().fold(0u64, |n, d| n.saturating_add(f32_len(f64::from(*d))).saturating_add(1));
    [s.line_width, s.miter_limit, s.dash_offset].iter().fold(128u64.saturating_add(dashes), |n, v| n.saturating_add(f32_len(f64::from(*v))))
}

/// The pixels of the alpha image (`/SMask`, or an explicit `/Mask`) of the image stream `s`,
/// from its own dictionary: it has a size of its own, which hayro-svg writes as a PNG apart.
fn mask_pixels(s: &Stream<'_>) -> u64 {
    let Some(mask) = s.dict().get::<Stream<'_>>(SMASK).or_else(|| s.dict().get::<Stream<'_>>(MASK)) else {
        return 0;
    };
    let side = |k| mask.dict().get::<u32>(k).map_or(0, u64::from);
    side(WIDTH).saturating_mul(side(HEIGHT))
}

/// [`SvgSize`]'s estimate of the SVG `page` becomes, stopping soon after it passes `limit`.
///
/// Fails with [`Error::TilingOverlap`] for a tiling pattern the writer cannot lay out.
pub(super) fn estimate(page: &Page<'_>, w: f32, h: f32, settings: &InterpreterSettings, limit: u64) -> Result<u64, Error> {
    // The counting pass takes all of the caller's flags as `also_cancelled`, beside its own
    // budget flag, so any of them stops it at the next operator. The writing pass stops at once
    // for a caller who has already cancelled, so there is nothing to count.
    if settings.is_cancelled() {
        return Ok(0);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let settings = InterpreterSettings {
        cancelled: Some(stop.clone()),
        also_cancelled: settings.cancelled.iter().chain(&settings.also_cancelled).cloned().collect(),
        ..settings.clone()
    };
    let cache = InterpreterCache::new();
    let mut ctx =
        Context::new(page.initial_transform(true).to_kurbo(), kurbo::Rect::new(0.0, 0.0, w.into(), h.into()), &cache, page.xref(), settings);
    let mut size = SvgSize { bytes: DOCUMENT_BYTES, limit, stop, seen: HashSet::new(), masked: false, blended: false, overlap: false };
    interpret_page(page, &mut ctx, &mut size);
    if size.overlap { Err(Error::TilingOverlap) } else { Ok(size.bytes) }
}

/// A device that only adds up about how much SVG each draw becomes: an element with its paint
/// and transform about 128 bytes, each path command and coordinate as written, the stroke
/// properties and every dash entry of a stroke, each image pixel
/// [`PIXEL_BYTES`], and the group hayro-svg wraps each path and glyph in while a soft mask or
/// blend mode is set. A shading fill adds the raster hayro-svg draws of its whole box, unclipped.
/// Tiling cells, outline glyph paths, Type 3 glyphs and soft masks are counted once per key
/// hayro-svg writes them under, as it does. Past `limit` it sets `stop`, the interpreter's cancel flag.
struct SvgSize {
    bytes: u64,
    limit: u64,
    stop: Arc<AtomicBool>,
    seen: HashSet<u128>,
    masked: bool,
    blended: bool,
    /// A tiling pattern reaches over more cells than the writer lays out.
    overlap: bool,
}

impl SvgSize {
    fn element(&mut self, extra: u64) {
        self.bytes = self.bytes.saturating_add(128).saturating_add(extra);
        if self.bytes > self.limit {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    fn add_path(&mut self, path: &kurbo::BezPath) {
        self.element(path_bytes(path));
    }

    /// Whether `key` is new, so what hayro-svg writes once for it is still to count.
    fn first(&mut self, key: u128) -> bool {
        !self.stop.load(Ordering::Relaxed) && self.seen.insert(key)
    }

    fn stroke(&mut self, s: &StrokeProps) {
        self.element(stroke_bytes(s));
    }

    /// A pattern paint of `path` drawn with `transform`, keyed and sized as hayro-svg's
    /// `write_paint` and `render_shading_texture` do.
    fn paint<'a>(&mut self, paint: &Paint<'a>, path: &kurbo::BezPath, transform: kurbo::Affine, line_width: Option<f32>) {
        use kurbo::Shape as _;
        let Paint::Pattern(pattern) = paint else { return };
        match pattern.as_ref() {
            Pattern::Shading(s) => {
                let mut b = path.bounding_box();
                if let Some(w) = line_width {
                    b = b.inflate(f64::from(w), f64::from(w));
                }
                let b = (transform * b.to_path(0.0)).bounding_box();
                let bits = |lo: f64, hi: f64| (u128::from(lo.to_bits()) << 64) | u128::from(hi.to_bits());
                if self.first((s.cache_key(), (bits(b.x0, b.x1), bits(b.y0, b.y1))).cache_key()) {
                    // A side that is not finite is past any budget (the cast saturates).
                    let side = |v: f64| if v.is_finite() { v.max(1.0).ceil() } else { f64::MAX };
                    self.element((side(b.width()) * side(b.height()) * PIXEL_BYTES as f64) as u64);
                }
            }
            Pattern::Tiling(t) => {
                if self.first((t.cache_key(), transform.inverse().cache_key()).cache_key()) {
                    if t.overlap_exceeds_cap() {
                        self.overlap = true;
                        self.stop.store(true, Ordering::Relaxed);
                        return;
                    }
                    for (dx, dy) in t.tile_cell_offsets() {
                        let _ = t.interpret(self, kurbo::Affine::translate((dx - t.bbox.x0, dy - t.bbox.y0)), false);
                    }
                }
            }
        }
    }

    /// The group hayro-svg's `with_group` wraps a path or glyph in.
    fn group(&mut self) {
        if self.masked || self.blended {
            self.element(0);
        }
    }

    fn mask(&mut self, mask: Option<SoftMask<'_>>) {
        if let Some(mask) = mask
            && self.first(mask.cache_key())
        {
            mask.interpret(self);
        }
    }
}

impl<'a> Device<'a> for SvgSize {
    fn set_soft_mask(&mut self, mask: Option<SoftMask<'a>>) {
        self.masked = mask.is_some();
        self.mask(mask);
    }
    fn set_blend_mode(&mut self, mode: BlendMode) {
        self.blended = mode != BlendMode::Normal;
    }
    fn draw_path(&mut self, path: &kurbo::BezPath, transform: kurbo::Affine, paint: &Paint<'a>, mode: &PathDrawMode) {
        self.group();
        self.element(path_bytes(path).saturating_add(transform_bytes(transform)));
        let line_width = match mode {
            PathDrawMode::Stroke(s) => {
                self.stroke(s);
                Some(s.line_width)
            }
            PathDrawMode::Fill(_) => None,
        };
        self.paint(paint, path, transform, line_width);
    }
    fn push_clip_path(&mut self, clip: &ClipPath) {
        self.add_path(&clip.path);
    }
    fn push_transparency_group(&mut self, _: f32, mask: Option<SoftMask<'a>>, _: BlendMode) {
        self.element(0);
        self.mask(mask);
    }
    fn draw_glyph(&mut self, glyph: &Glyph<'a>, transform: kurbo::Affine, glyph_transform: kurbo::Affine, paint: &Paint<'a>, mode: &GlyphDrawMode) {
        // hayro-svg writes the group even around a glyph it then leaves out.
        self.group();
        self.element(transform_bytes(transform).saturating_add(transform_bytes(glyph_transform)));
        let line_width = match mode {
            GlyphDrawMode::Invisible | GlyphDrawMode::Clip => return,
            GlyphDrawMode::Stroke(s) => {
                self.stroke(s);
                Some(s.line_width)
            }
            GlyphDrawMode::Fill => None,
        };
        match glyph {
            Glyph::Outline(o) => {
                let outline = o.outline();
                // hayro-svg writes the path into `<defs>` once per glyph and glyph transform.
                // The path is written with the glyph transform applied, so its coordinates and the
                // paint's box are those of the displayed glyph.
                let shown = glyph_transform * outline;
                if self.first((o.identifier().cache_key(), glyph_transform.cache_key()).cache_key()) {
                    self.add_path(&shown);
                }
                if matches!(paint, Paint::Pattern(_)) {
                    self.paint(paint, &shown, transform, line_width);
                }
            }
            Glyph::Type3(t) => {
                let key = ((t.cache_key(), transform.cache_key()), (glyph_transform.cache_key(), paint.cache_key())).cache_key();
                if self.first(key) {
                    t.interpret(self, transform, glyph_transform, paint);
                }
            }
        }
    }
    fn draw_image(&mut self, image: Image<'a, '_>, transform: kurbo::Affine) {
        let (w, h) = (image.width(), image.height());
        self.element(PIXEL_BYTES.saturating_mul(u64::from(w)).saturating_mul(u64::from(h)).saturating_add(transform_bytes(transform)));
        // An alpha image has a size of its own, and is written as a PNG of its own.
        if let Image::Raster(r) = &image {
            self.element(PIXEL_BYTES.saturating_mul(mask_pixels(r.stream())));
        }
        // hayro-svg draws an image mask filled with a pattern as its box path filled with that
        // paint, in a group masked by the image.
        if let Image::Stencil(s) = &image
            && !self.stop.load(Ordering::Relaxed)
        {
            use kurbo::Shape as _;
            let rect = kurbo::Rect::new(0.0, 0.0, f64::from(w), f64::from(h)).to_path(0.1);
            // Only the paint is wanted, so ask for the smallest decode the codec allows.
            s.with_stencil(
                |_, paint| {
                    if matches!(paint, Paint::Pattern(_)) {
                        self.element(0);
                        self.element(path_bytes(&rect).saturating_add(transform_bytes(transform)));
                        self.paint(paint, &rect, transform, None);
                    }
                },
                Some((1, 1)),
            );
        }
    }
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}
