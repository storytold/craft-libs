//! An estimate, meant to err high, of how much SVG text hayro-svg writes for a page, without writing it.

use crate::interpret::font::Glyph;
use crate::interpret::pattern::Pattern;
use crate::interpret::{
    BlendMode, CacheKey, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask,
    TransformExt, interpret_page,
};
use crate::syntax::page::Page;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The most SVG one pixel of an image or shading raster becomes: a PNG of 4-byte pixels with
/// each row's filter byte is at most 5 bytes a pixel and base64 makes 4 of every 3, and an image
/// whose soft mask has another size also writes the mask as a PNG.
pub(super) const PIXEL_BYTES: u64 = 8;

/// [`SvgSize`]'s estimate of the SVG `page` becomes, stopping soon after it passes `limit`.
pub(super) fn estimate(page: &Page<'_>, w: f32, h: f32, settings: &InterpreterSettings, limit: u64) -> u64 {
    let stop = Arc::new(AtomicBool::new(false));
    let settings = InterpreterSettings { cancelled: Some(stop.clone()), ..settings.clone() };
    let cache = InterpreterCache::new();
    let mut ctx =
        Context::new(page.initial_transform(true).to_kurbo(), kurbo::Rect::new(0.0, 0.0, w.into(), h.into()), &cache, page.xref(), settings);
    let mut size = SvgSize { bytes: 0, limit, stop, seen: HashSet::new(), masked: false, blended: false };
    interpret_page(page, &mut ctx, &mut size);
    size.bytes
}

/// A device that only adds up about how much SVG each draw becomes: an element with its paint
/// and transform about 128 bytes, each path segment at most 64, each image pixel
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
}

impl SvgSize {
    fn element(&mut self, extra: u64) {
        self.bytes = self.bytes.saturating_add(128).saturating_add(extra);
        if self.bytes > self.limit {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    fn add_path(&mut self, path: &kurbo::BezPath) {
        self.element(64u64.saturating_mul(path.elements().len() as u64));
    }

    /// Whether `key` is new, so what hayro-svg writes once for it is still to count.
    fn first(&mut self, key: u128) -> bool {
        !self.stop.load(Ordering::Relaxed) && self.seen.insert(key)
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
                    let _ = t.interpret(self, kurbo::Affine::translate((-t.bbox.x0, -t.bbox.y0)), false);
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
        self.add_path(path);
        let line_width = match mode {
            PathDrawMode::Stroke(s) => Some(s.line_width),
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
        self.element(0);
        let line_width = match mode {
            GlyphDrawMode::Invisible | GlyphDrawMode::Clip => return,
            GlyphDrawMode::Stroke(s) => Some(s.line_width),
            GlyphDrawMode::Fill => None,
        };
        match glyph {
            Glyph::Outline(o) => {
                let outline = o.outline();
                // hayro-svg writes the path into `<defs>` once per glyph and glyph transform.
                if self.first((o.identifier().cache_key(), glyph_transform.cache_key()).cache_key()) {
                    self.add_path(&outline);
                }
                // It sizes a glyph's paint from its outline before the glyph transform.
                if matches!(paint, Paint::Pattern(_)) {
                    self.paint(paint, &outline, transform, line_width);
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
        self.element(PIXEL_BYTES.saturating_mul(u64::from(w)).saturating_mul(u64::from(h)));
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
                        self.add_path(&rect);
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
