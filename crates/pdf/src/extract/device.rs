//! The interpreter device that collects a page's items.

use super::text::{FontTable, Lines, TextGlyph};
use super::{Dropped, ImageItem, Item, Limits, Paint, PathItem, Stroke, Used};
use hayro_interpret::font::Glyph;
use hayro_interpret::pattern::Pattern;
use hayro_interpret::{
    BlendMode, CacheKey, ClipPath, Device, FillRule, GlyphDrawMode, Image, ImageData, LumaData, PathDrawMode, SoftMask, StrokeProps,
};
use kurbo::{Affine, BezPath, Cap, Join, PathEl, Point, Rect, Shape};
use std::collections::HashSet;

/// Most open clips tracked at once, and most soft masks remembered; the clips past the cap are
/// counted when they are pushed, so each item is checked against a bounded number of clips.
const MAX_TRACKED: usize = 256;

pub(super) struct Collector<'f> {
    fonts: &'f mut FontTable,
    limits: Limits,
    used: Used,
    items: Vec<Item>,
    dropped: Dropped,
    lines: Lines,
    /// Opacity of the enclosing transparency groups, multiplied; one entry per open group.
    opacity: Vec<f32>,
    /// The cache keys of the soft masks counted (at most [`MAX_TRACKED`]), so a mask the
    /// interpreter sets and unsets around each paint is counted once.
    soft_masks: HashSet<u128>,
    /// The fill just pushed, which a stroke of the same path joins (`B`).
    last_fill: Option<usize>,
    /// In the stroke pass of a text operator that fills and strokes (`2 Tr`): its glyphs were
    /// read in the fill pass.
    text_stroke_pass: bool,
    /// Where the runs begin that glyphs with a transparent fill went into, as (item, run), when
    /// nothing else has been read since: the stroke pass gives them the stroke paint.
    hidden_fill: Option<(usize, usize)>,
    /// How many clip paths are open.
    clip_depth: usize,
    /// The open clips that no item has been cut by yet, innermost last, with their depth.
    clips: Vec<Clip>,
    exceeded: bool,
}

/// An open clip path not counted yet: it is counted once the first item drawn under it may be
/// cut by it.
struct Clip {
    /// How many clips were open outside it.
    depth: usize,
    /// The clip's area when it is an axis-aligned rectangle, which an item inside it isn't cut by.
    rect: Option<Rect>,
}

impl<'f> Collector<'f> {
    pub(super) fn new(fonts: &'f mut FontTable, limits: Limits, used: Used) -> Self {
        Self {
            fonts,
            limits,
            used,
            items: Vec::new(),
            dropped: Dropped::default(),
            lines: Lines::default(),
            opacity: Vec::new(),
            soft_masks: HashSet::new(),
            last_fill: None,
            text_stroke_pass: false,
            hidden_fill: None,
            clip_depth: 0,
            clips: Vec::new(),
            exceeded: false,
        }
    }

    pub(super) fn exceeded(&self) -> bool {
        self.exceeded
    }

    pub(super) fn finish(self) -> (Vec<Item>, Dropped, Used) {
        (self.items, self.dropped, self.used)
    }

    fn group_opacity(&self) -> f32 {
        self.opacity.last().copied().unwrap_or(1.0)
    }

    fn hidden(&self) -> bool {
        self.group_opacity() <= 0.0
    }

    /// Reserve room for one more item, or record that the limit is exceeded.
    fn take_item(&mut self) -> bool {
        if self.exceeded || self.used.items >= self.limits.max_items {
            self.exceeded = true;
            return false;
        }
        self.used.items += 1;
        true
    }

    /// Count each open clip that an item with `bounds` may be cut by; a rectangle containing
    /// the item (a form's `/BBox`, a page-sized clip) cuts nothing.
    fn clipped(&mut self, bounds: Rect) {
        let counted = &mut self.dropped.clips;
        self.clips.retain(|clip| {
            let cuts = clip.rect.is_none_or(|rect| rect.union(bounds) != rect);
            if cuts {
                *counted += 1;
            }
            !cuts
        });
    }

    /// Count a soft mask the first time it is seen.
    fn soft_mask(&mut self, mask: &SoftMask<'_>) {
        let key = mask.cache_key();
        if self.soft_masks.contains(&key) {
            return;
        }
        self.dropped.soft_masks += 1;
        if self.soft_masks.len() < MAX_TRACKED {
            self.soft_masks.insert(key);
        }
    }

    /// The paint of a glyph: a solid colour, or black for a pattern, with the group opacity.
    fn text_paint(&self, paint: &hayro_interpret::Paint<'_>) -> Paint {
        match paint {
            hayro_interpret::Paint::Color(color) => with_opacity(color.to_rgba().to_rgba8(), self.group_opacity()),
            hayro_interpret::Paint::Pattern(_) => with_opacity([0, 0, 0, 255], self.group_opacity()),
        }
    }

    /// The solid colour of `paint` with the group opacity applied, or `None` for a pattern
    /// paint (counted) or a fully transparent colour.
    fn solid(&mut self, paint: &hayro_interpret::Paint<'_>) -> Option<Paint> {
        match paint {
            hayro_interpret::Paint::Color(color) => {
                let paint = with_opacity(color.to_rgba().to_rgba8(), self.group_opacity());
                (paint.rgba[3] > 0).then_some(paint)
            }
            hayro_interpret::Paint::Pattern(pattern) => {
                match pattern.as_ref() {
                    Pattern::Shading(_) => self.dropped.shadings += 1,
                    Pattern::Tiling(_) => self.dropped.patterns += 1,
                }
                None
            }
        }
    }

    fn push_path(&mut self, path: BezPath, fill: Option<Paint>, stroke: Option<(Paint, Stroke)>, even_odd: bool) -> Option<usize> {
        let elements = path.elements().len();
        if self.used.elements.saturating_add(elements) > self.limits.max_path_elements {
            self.exceeded = true;
            return None;
        }
        if !self.take_item() {
            return None;
        }
        self.used.elements += elements;
        self.hidden_fill = None;
        self.clipped(painted_bounds(&path, stroke.as_ref().map(|(_, stroke)| stroke)));
        // Glyphs drawn after this item go in front of it, so they start a new line.
        self.lines.close();
        self.items.push(Item::Path(PathItem { path, fill, stroke, even_odd }));
        Some(self.items.len() - 1)
    }

    /// Join a stroke to the fill just pushed when both draw the same path.
    fn join_stroke(&mut self, path: &BezPath, stroke: &(Paint, Stroke)) -> bool {
        let Some(index) = self.last_fill.take() else { return false };
        let joined = match self.items.get_mut(index) {
            Some(Item::Path(item)) if item.stroke.is_none() && item.path == *path => {
                item.stroke = Some(stroke.clone());
                true
            }
            _ => false,
        };
        if joined {
            // A clip pushed since the fill may cut the stroke.
            self.clipped(painted_bounds(path, Some(&stroke.1)));
        }
        joined
    }

    /// Read one glyph; the position of the run it went into, as (item, run).
    fn glyph(&mut self, glyph: &Glyph<'_>, full: Affine, paint: &hayro_interpret::Paint<'_>, invisible: bool) -> Option<(usize, usize)> {
        let fill = self.text_paint(paint);
        let glyph = TextGlyph::new(glyph, full, fill, invisible, self.fonts)?;
        if matches!(paint, hayro_interpret::Paint::Pattern(_)) {
            self.dropped.text_paints += 1;
        }
        if glyph.unmapped {
            self.dropped.unmapped_glyphs += 1;
        }
        if self.used.glyphs >= self.limits.max_glyphs {
            self.exceeded = true;
            return None;
        }
        self.used.glyphs += 1;
        self.clipped(glyph.bounds());
        let (line, added) = self.lines.append(&glyph, &mut self.items);
        // The text bytes bound the output too: one glyph's Unicode mapping can be any length,
        // and so can a font's name, which each new run holds.
        if self.used.text_bytes.saturating_add(added) > self.limits.max_text_bytes {
            self.exceeded = true;
            return None;
        }
        self.used.text_bytes += added;
        if let Some(line) = line
            && self.take_item()
        {
            self.items.push(Item::Text(line));
            self.lines.opened(self.items.len() - 1, &glyph);
        }
        self.lines.position(&self.items)
    }

    /// Give the runs read with a transparent fill the paint of the stroke that follows.
    fn stroke_hidden_fill(&mut self, paint: &hayro_interpret::Paint<'_>) {
        let Some((first, from)) = self.hidden_fill.take() else { return };
        let stroke = self.text_paint(paint);
        for (index, item) in self.items.iter_mut().enumerate().skip(first) {
            if let Item::Text(line) = item {
                let skip = if index == first { from } else { 0 };
                line.runs.iter_mut().skip(skip).for_each(|run| run.fill = stroke);
            }
        }
    }

    fn raster(&mut self, image: &hayro_interpret::RasterImage<'_>, transform: Affine) {
        let declared = u64::from(image.width()).saturating_mul(u64::from(image.height()));
        if self.used.pixels.saturating_add(declared) > self.limits.max_image_pixels {
            self.dropped.images += 1;
            return;
        }
        let mut decoded = None;
        let budget = self.pixels_left();
        image.with_rgba(
            |data, alpha| {
                let (sx, sy) = data.scale_factors();
                decoded = rgba_of(&data, alpha.as_ref(), budget).map(|(width, height, rgba)| {
                    // Pixels of a larger size than the decoded image's cover the same area.
                    let scale =
                        (f64::from(sx) * f64::from(data.width()) / f64::from(width), f64::from(sy) * f64::from(data.height()) / f64::from(height));
                    ((width, height, rgba), scale)
                });
            },
            None,
        );
        let Some(((width, height, rgba), scale)) = decoded else {
            self.dropped.images += 1;
            return;
        };
        self.push_image(width, height, rgba, transform, scale);
    }

    fn stencil(&mut self, image: &hayro_interpret::StencilImage<'_, '_>, transform: Affine) {
        let declared = u64::from(image.width()).saturating_mul(u64::from(image.height()));
        if self.used.pixels.saturating_add(declared) > self.limits.max_image_pixels {
            self.dropped.images += 1;
            return;
        }
        let mut decoded = None;
        let mut pattern = None;
        let budget = self.pixels_left();
        image.with_stencil(
            |mask, paint| match paint {
                hayro_interpret::Paint::Color(color) => {
                    decoded = stencil_rgba(&mask, color.to_rgba().to_rgba8(), budget)
                        .map(|pixels| (pixels, (f64::from(mask.scale_factors.0), f64::from(mask.scale_factors.1))));
                }
                hayro_interpret::Paint::Pattern(kind) => pattern = Some(matches!(kind.as_ref(), Pattern::Shading(_))),
            },
            None,
        );
        if let Some(shading) = pattern {
            if shading {
                self.dropped.shadings += 1;
            } else {
                self.dropped.patterns += 1;
            }
            return;
        }
        let Some(((width, height, rgba), scale)) = decoded else {
            self.dropped.images += 1;
            return;
        };
        self.push_image(width, height, rgba, transform, scale);
    }

    fn pixels_left(&self) -> u64 {
        self.limits.max_image_pixels.saturating_sub(self.used.pixels)
    }

    fn push_image(&mut self, width: u32, height: u32, mut rgba: Vec<u8>, transform: Affine, (sx, sy): (f64, f64)) {
        let pixels = u64::from(width).saturating_mul(u64::from(height));
        if self.used.pixels.saturating_add(pixels) > self.limits.max_image_pixels {
            self.dropped.images += 1;
            return;
        }
        if !self.take_item() {
            return;
        }
        let opacity = self.group_opacity();
        if opacity < 1.0 {
            for alpha in rgba.iter_mut().skip(3).step_by(4) {
                *alpha = scale_alpha(*alpha, opacity);
            }
        }
        self.used.pixels += pixels;
        self.hidden_fill = None;
        let xf = transform * Affine::scale_non_uniform(sx, sy);
        self.clipped(xf.transform_rect_bbox(Rect::new(0.0, 0.0, f64::from(width), f64::from(height))));
        self.lines.close();
        self.items.push(Item::Image(ImageItem { width, height, rgba, xf }));
    }
}

impl<'a> Device<'a> for Collector<'_> {
    fn set_soft_mask(&mut self, mask: Option<SoftMask<'a>>) {
        if let Some(mask) = &mask {
            self.soft_mask(mask);
        }
    }

    fn set_blend_mode(&mut self, _: BlendMode) {}

    fn draw_path(&mut self, path: &BezPath, transform: Affine, paint: &hayro_interpret::Paint<'a>, mode: &PathDrawMode) {
        if self.exceeded || self.hidden() || path.is_empty() {
            self.last_fill = None;
            return;
        }
        let path = transform * path.clone();
        match mode {
            PathDrawMode::Fill(rule) => {
                self.last_fill = None;
                if let Some(fill) = self.solid(paint) {
                    self.last_fill = self.push_path(path, Some(fill), None, matches!(rule, FillRule::EvenOdd));
                }
            }
            PathDrawMode::Stroke(props) => {
                let Some(colour) = self.solid(paint) else {
                    self.last_fill = None;
                    return;
                };
                let stroke = (colour, stroke_style(props, transform));
                if !self.join_stroke(&path, &stroke) {
                    self.push_path(path, None, Some(stroke), false);
                }
            }
        }
    }

    fn push_clip_path(&mut self, clip: &ClipPath) {
        if self.clips.len() >= MAX_TRACKED {
            // Not tracked: counted now, as one that may cut something.
            self.dropped.clips += 1;
        } else {
            self.clips.push(Clip { depth: self.clip_depth, rect: rectangle(&clip.path) });
        }
        self.clip_depth = self.clip_depth.saturating_add(1);
    }

    fn push_transparency_group(&mut self, opacity: f32, mask: Option<SoftMask<'a>>, _: BlendMode) {
        if let Some(mask) = &mask {
            self.soft_mask(mask);
        }
        let opacity = if opacity.is_finite() { opacity.clamp(0.0, 1.0) } else { 1.0 };
        self.opacity.push(self.group_opacity() * opacity);
    }

    fn draw_glyph(
        &mut self,
        glyph: &Glyph<'a>,
        transform: Affine,
        glyph_transform: Affine,
        paint: &hayro_interpret::Paint<'a>,
        mode: &GlyphDrawMode,
    ) {
        self.last_fill = None;
        if self.exceeded || self.hidden() {
            return;
        }
        let full = transform * glyph_transform;
        match mode {
            // Text that only clips paints nothing itself, but what is painted through its clip
            // shows it: its characters are kept, as invisible text. The clip is counted where it
            // is pushed.
            GlyphDrawMode::Clip | GlyphDrawMode::Invisible => {
                self.hidden_fill = None;
                self.glyph(glyph, full, paint, true);
            }
            GlyphDrawMode::Fill => {
                let position = self.glyph(glyph, full, paint, false);
                // Text that is also stroked (Type 3 glyphs never are) takes the stroke paint when
                // its fill paints nothing: the stroke pass sets it on these runs.
                let hidden = matches!(glyph, Glyph::Outline(_)) && self.text_paint(paint).rgba[3] == 0;
                self.hidden_fill = if hidden { self.hidden_fill.or(position) } else { None };
            }
            GlyphDrawMode::Stroke(_) if self.text_stroke_pass => self.stroke_hidden_fill(paint),
            GlyphDrawMode::Stroke(_) => {
                self.hidden_fill = None;
                self.glyph(glyph, full, paint, false);
            }
        }
    }

    fn text_stroke_pass(&mut self, replay: bool) {
        self.text_stroke_pass = replay;
    }

    fn draw_image(&mut self, image: Image<'a, '_>, transform: Affine) {
        self.last_fill = None;
        if self.exceeded || self.hidden() {
            return;
        }
        match image {
            Image::Raster(raster) => self.raster(&raster, transform),
            Image::Stencil(stencil) => self.stencil(&stencil, transform),
        }
    }

    fn pop_clip_path(&mut self) {
        self.clip_depth = self.clip_depth.saturating_sub(1);
        if self.clips.last().is_some_and(|clip| clip.depth >= self.clip_depth) {
            self.clips.pop();
        }
    }

    fn pop_transparency_group(&mut self) {
        self.opacity.pop();
    }
}

fn with_opacity([r, g, b, a]: [u8; 4], opacity: f32) -> Paint {
    Paint { rgba: [r, g, b, scale_alpha(a, opacity)] }
}

fn scale_alpha(alpha: u8, opacity: f32) -> u8 {
    if opacity >= 1.0 { alpha } else { (f32::from(alpha) * opacity.max(0.0)).round().clamp(0.0, 255.0) as u8 }
}

fn stroke_style(props: &StrokeProps, transform: Affine) -> Stroke {
    let scale = transform.determinant().abs().sqrt();
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let points = |value: f32| f64::from(value) * scale;
    Stroke {
        width: points(props.line_width.max(0.0)),
        cap: props.line_cap,
        join: props.line_join,
        miter_limit: f64::from(props.miter_limit),
        dashes: props.dash_array.iter().map(|&dash| points(dash)).collect(),
        dash_offset: points(props.dash_offset),
    }
}

/// The image as straight-alpha RGBA8, with its width and height. A mask larger than the image
/// gives the image the mask's size (each pixel of the image repeated), so the mask keeps its
/// shape; a smaller mask is sampled at the nearest pixel.
fn rgba_of(data: &ImageData, alpha: Option<&LumaData>, budget: u64) -> Option<(u32, u32, Vec<u8>)> {
    let (width, height) = (data.width(), data.height());
    let mask = alpha.filter(|mask| mask.width > 0 && mask.height > 0);
    let (out_width, out_height) = mask.map_or((width, height), |mask| (width.max(mask.width), height.max(mask.height)));
    let pixels = usize::try_from(out_width).ok()?.checked_mul(usize::try_from(out_height).ok()?)?;
    if pixels == 0 || u64::try_from(pixels).ok()? > budget {
        return None;
    }
    let source = usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)?;
    let source_len = match data {
        ImageData::Rgb(rgb) => rgb.data.len() / 3,
        ImageData::Luma(luma) => luma.data.len(),
    };
    if source == 0 || source_len < source {
        return None;
    }
    let mut out = Vec::with_capacity(pixels.checked_mul(4)?);
    for y in 0..u64::from(out_height) {
        let row = y * u64::from(height) / u64::from(out_height) * u64::from(width);
        for x in 0..u64::from(out_width) {
            let at = usize::try_from(row + x * u64::from(width) / u64::from(out_width)).ok()?;
            match data {
                ImageData::Rgb(rgb) => {
                    out.extend_from_slice(rgb.data.get(at * 3..at * 3 + 3)?);
                    out.push(255);
                }
                ImageData::Luma(luma) => {
                    let value = *luma.data.get(at)?;
                    out.extend_from_slice(&[value, value, value, 255]);
                }
            }
        }
    }
    if let Some(mask) = mask {
        apply_mask(&mut out, out_width, out_height, mask);
    }
    Some((out_width, out_height, out))
}

fn apply_mask(rgba: &mut [u8], width: u32, height: u32, mask: &LumaData) {
    if mask.width == 0 || mask.height == 0 {
        return;
    }
    let (w, h) = (u64::from(width), u64::from(height));
    let (mw, mh) = (u64::from(mask.width), u64::from(mask.height));
    for (index, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let index = index as u64;
        let (x, y) = (index % w, index / w);
        let (mx, my) = (x * mw / w, y * mh / h);
        let sample = usize::try_from(my * mw + mx).ok().and_then(|at| mask.data.get(at));
        if let (Some(&sample), Some(alpha)) = (sample, pixel.get_mut(3)) {
            *alpha = sample;
        }
    }
}

/// A stencil mask as an image of its paint colour, with the mask as coverage.
fn stencil_rgba(mask: &LumaData, [r, g, b, a]: [u8; 4], budget: u64) -> Option<(u32, u32, Vec<u8>)> {
    let pixels = usize::try_from(mask.width).ok()?.checked_mul(usize::try_from(mask.height).ok()?)?;
    if pixels == 0 || mask.data.len() < pixels || u64::try_from(pixels).ok()? > budget {
        return None;
    }
    let mut out = Vec::with_capacity(pixels.checked_mul(4)?);
    for &coverage in mask.data.iter().take(pixels) {
        let alpha = (u16::from(coverage) * u16::from(a) + 127) / 255;
        out.extend_from_slice(&[r, g, b, u8::try_from(alpha).unwrap_or(u8::MAX)]);
    }
    Some((mask.width, mask.height, out))
}

/// The area of `path` when it is one axis-aligned rectangle: a single contour through the four
/// corners of its bounding box, each edge horizontal or vertical.
fn rectangle(path: &BezPath) -> Option<Rect> {
    let mut corners: Vec<Point> = Vec::with_capacity(5);
    for (index, element) in path.elements().iter().enumerate() {
        match element {
            PathEl::MoveTo(point) if index == 0 => corners.push(*point),
            PathEl::LineTo(point) if index > 0 => corners.push(*point),
            PathEl::ClosePath if index + 1 == path.elements().len() => {}
            _ => return None,
        }
    }
    if corners.len() == 5 && corners.first() == corners.last() {
        corners.pop();
    }
    let bounds = path.bounding_box();
    let [a, b, c, d] = corners.as_slice() else { return None };
    let ring = [*a, *b, *c, *d, *a];
    // Transforms leave rounding error in coordinates that are equal on paper.
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-6;
    let on_corner = |p: &Point| (near(p.x, bounds.x0) || near(p.x, bounds.x1)) && (near(p.y, bounds.y0) || near(p.y, bounds.y1));
    let edges_straight = ring.iter().zip(ring.iter().skip(1)).all(|(p, q)| near(p.x, q.x) != near(p.y, q.y));
    // Opposite corners must differ in both axes, or the contour retraces an edge (A, B, A, D).
    let diagonal = |p: &Point, q: &Point| !near(p.x, q.x) && !near(p.y, q.y);
    let four_corners = diagonal(a, c) && diagonal(b, d);
    (bounds.width() > 1e-6 && bounds.height() > 1e-6 && ring.iter().all(on_corner) && edges_straight && four_corners).then_some(bounds)
}

/// The bounds of what a path paints: a stroke reaches half its width out, further at miter joins
/// (up to the miter limit) and square caps (√2).
fn painted_bounds(path: &BezPath, stroke: Option<&Stroke>) -> Rect {
    let bounds = path.bounding_box();
    let Some(stroke) = stroke else { return bounds };
    let reach = if stroke.join == Join::Miter { stroke.miter_limit.max(1.0) } else { 1.0 };
    let reach = if stroke.cap == Cap::Square { reach.max(std::f64::consts::SQRT_2) } else { reach };
    let out = stroke.width / 2.0 * reach;
    if out.is_finite() { bounds.inflate(out, out) } else { Rect::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::INFINITY) }
}
