use crate::{ColorReplacement, RenderCache, derive_settings};
use hayro_interpret::color::Color;
use hayro_interpret::encode::EncodedShadingPattern;
use hayro_interpret::font::Glyph;
use hayro_interpret::pattern::Pattern;
use hayro_interpret::{
    BlendMode, CacheKey, ClipPath, Device, FillRule, GlyphDrawMode, ImageData, InterpreterWarning,
    LumaData, MaskType, Paint, PathDrawMode, RgbData, SoftMask, StrokeProps, WarningSinkFn,
};
use kurbo::{Affine, BezPath, Point, Rect, Shape, Vec2};
use pic_scale::{
    ImageSize, ImageStore, ImageStoreMut, PicScaleError, Resampling, ResamplingFunction, Scaler,
};
use std::collections::{HashMap, HashSet};
use std::mem::size_of;
use std::rc::Rc;
use std::sync::Arc;
use vello_cpu::color::DynamicColor;
use vello_cpu::color::palette::css::BLACK;
use vello_cpu::color::{AlphaColor, PremulRgba8, Srgb};
use vello_cpu::peniko::{ColorStop, Compose, Fill, Gradient, ImageQuality, ImageSampler, Mix};
use vello_cpu::{
    Image, ImageSource, Mask, PaintType, Pixmap, RenderContext, RenderSettings, peniko,
};

/// PdfCraft patch: largest image drawn, in pixels (2^28 ≈ 268 MP, well above real page images).
const MAX_IMAGE_PIXELS: u64 = 1 << 28;

/// PdfCraft patch: source axes allowed into CatmullRom planning. Unlike the final pixmap,
/// sources need not fit u16: a 65536-pixel strip can safely shrink to a 16-pixel image.
/// This resource cap follows the existing CCITT column limit; the filter-work estimate below
/// additionally bounds tables/scratch before entering the opaque PicScale planner.
const MAX_RESAMPLING_SOURCE_SIDE: u32 = 1 << 20;
const MAX_RESAMPLING_PLAN_BYTES: usize = 128 << 20;

/// PdfCraft patch: source, intermediate and RGBA byte lengths, independent of backend sides.
fn source_byte_len(width: u32, height: u32, channels: usize, max_pixels: u64) -> Option<usize> {
    if width == 0 || height == 0 || !matches!(channels, 1 | 3 | 4) {
        return None;
    }
    let pixels = u64::from(width).checked_mul(u64::from(height))?;
    if pixels > max_pixels {
        return None;
    }
    let pixels = usize::try_from(pixels).ok()?;
    let rgba_len = pixels.checked_mul(4)?;
    if rgba_len > isize::MAX as usize {
        return None;
    }
    pixels.checked_mul(channels)
}

/// PdfCraft patch: only final pixmaps/padded glyphs need to fit the backend's u16 sides.
fn image_byte_len(width: u32, height: u32, channels: usize, max_pixels: u64) -> Option<usize> {
    if width > u32::from(u16::MAX) || height > u32::from(u16::MAX) {
        return None;
    }
    source_byte_len(width, height, channels, max_pixels)
}

/// PdfCraft patch: conservative CatmullRom planning work for one axis in PicScale 0.7.12.
/// Its four-tap kernel grows on downscaling. Include float/32-aligned i16 weights, temporary
/// float/f64/usize tap arrays and two copies of the bounds. This is a size estimate, not a
/// fallible reserve inside PicScale or a bound on total renderer memory.
fn filter_plan_bytes(source: u32, target: u32) -> Option<usize> {
    if source == target {
        return Some(0);
    }
    let (source, target) = (usize::try_from(source).ok()?, usize::try_from(target).ok()?);
    if target == 0 {
        return None;
    }
    let taps = source.checked_mul(4)?.div_ceil(target).max(4);
    let aligned_taps = taps.div_ceil(32).checked_mul(32)?;
    let float_weights = taps.checked_mul(target)?.checked_mul(size_of::<f32>())?;
    let fixed_weights = aligned_taps
        .checked_mul(target)?
        .checked_mul(size_of::<i16>())?;
    let tap_scratch = taps.checked_mul(size_of::<f32>() + size_of::<f64>() + size_of::<usize>())?;
    let bounds = target.checked_mul(4)?.checked_mul(size_of::<usize>())?;
    float_weights
        .checked_add(fixed_weights)?
        .checked_add(tap_scratch)?
        .checked_add(bounds)
}

/// PdfCraft patch: alpha-aware RGBA plans also need source-sized premultiplication scratch.
/// Bound the combined scratch before planning, including a conservative crossed intermediate
/// (or four rows for a short target) when both convolution axes change.
fn resampling_scratch_byte_len(
    source: (u32, u32),
    target: (u32, u32),
    channels: usize,
    max_pixels: u64,
) -> Option<usize> {
    if source == target {
        return Some(0);
    }
    let alpha = if channels == 4 {
        source_byte_len(source.0, source.1, channels, max_pixels)?
    } else {
        0
    };
    let filter = if source.0 != target.0 && source.1 != target.1 {
        source_byte_len(source.0, target.1.max(4), channels, max_pixels)?
    } else {
        0
    };
    let len = alpha.checked_add(filter)?;
    let limit = max_pixels.saturating_mul(4).min(isize::MAX as u64);
    if u64::try_from(len).ok()? > limit {
        return None;
    }
    Some(len)
}

/// PdfCraft patch: validate output, crossed intermediate and filter-work bounds before planning.
/// Source width × target height also bounds PicScale's smaller single-threaded four-row scratch.
/// Nearest-neighbour (`!interpolate`) has none of those: it copies source pixels into the target,
/// so only the source and target buffers are bounded.
fn resampling_byte_len(
    source: (u32, u32),
    target: (u32, u32),
    channels: usize,
    data_len: usize,
    max_pixels: u64,
    interpolate: bool,
) -> Option<usize> {
    if source_byte_len(source.0, source.1, channels, max_pixels)? != data_len {
        return None;
    }
    let target_len = image_byte_len(target.0, target.1, channels, max_pixels)?;
    if !interpolate {
        return Some(target_len);
    }
    resampling_scratch_byte_len(source, target, channels, max_pixels)?;
    source_byte_len(source.0, target.1, channels, max_pixels)?;
    if source.0 > MAX_RESAMPLING_SOURCE_SIDE || source.1 > MAX_RESAMPLING_SOURCE_SIDE {
        return None;
    }
    let plan_bytes = filter_plan_bytes(source.0, target.0)?
        .checked_add(filter_plan_bytes(source.1, target.1)?)?;
    if plan_bytes > MAX_RESAMPLING_PLAN_BYTES {
        return None;
    }
    Some(target_len)
}

/// PdfCraft patch: image dimensions selected before allocating resampling buffers.
/// Exported for PdfCraft's small, metadata-only regression tests. `None` rejects invalid
/// sources/scales or an over-budget target/intermediate; the caller may retain a valid source.
/// `interpolate` selects the Catmull-Rom limits; nearest-neighbour (`false`) skips them.
#[doc(hidden)]
pub fn image_resampling_size(
    width: u32,
    height: u32,
    channels: usize,
    data_len: usize,
    x_scale: f32,
    y_scale: f32,
    max_pixels: u64,
    interpolate: bool,
) -> Option<(u32, u32)> {
    if !x_scale.is_finite() || !y_scale.is_finite() || x_scale <= 0.0 || y_scale <= 0.0 {
        return None;
    }
    let target = if x_scale < 1.0 || y_scale < 1.0 {
        let side = |size: u32, scale: f32| {
            (size as f32 * scale)
                .ceil()
                .max(1.0)
                .min((u16::MAX / 2) as f32) as u32
        };
        (side(width, x_scale), side(height, y_scale))
    } else {
        (width, height)
    };
    resampling_byte_len(
        (width, height),
        target,
        channels,
        data_len,
        max_pixels,
        interpolate,
    )?;
    Some(target)
}

/// The device pixels an image sample covers along each of the image's axes when drawn with
/// `transform`. PdfCraft patch: `None`, logged, for non-finite or collapsed geometry, which must
/// not reach the rasterizer.
fn image_scales(transform: &Affine) -> Option<(f32, f32)> {
    let (x, y) = x_y_advances(transform);
    let (x, y) = (x.length() as f32, y.length() as f32);
    let usable = |scale: f32| scale.is_finite() && scale > 0.0;
    if !transform.as_coeffs().iter().all(|v| v.is_finite()) || !usable(x) || !usable(y) {
        log::warn!("Image has an invalid transform and was skipped");
        return None;
    }
    Some((x, y))
}

/// Craft patch (skipped images): the pixels `Renderer::draw_image` adds on each side of a Type 3
/// glyph's image.
const GLYPH_IMAGE_FRAME: u32 = 2;

/// Craft patch (skipped images): what [`raster_plan`] needs to know of an image.
#[derive(Clone, Copy)]
struct RasterSource {
    size: (u32, u32),
    /// Of its color.
    channels: usize,
    /// Whether it is drawn with alpha of its own size.
    alpha: bool,
    interpolate: bool,
    one_bit: bool,
    /// Whether it is drawn as a Type 3 glyph's image, which gets a [`GLYPH_IMAGE_FRAME`].
    in_type3_glyph: bool,
}

impl RasterSource {
    /// An image drawn as RGB samples under `alpha`.
    fn rgb_under(alpha: &LumaData, in_type3_glyph: bool) -> Self {
        Self {
            size: (alpha.width, alpha.height),
            channels: 3,
            alpha: true,
            interpolate: alpha.interpolate,
            one_bit: alpha.one_bit,
            in_type3_glyph,
        }
    }

    /// Whether the image is shrunk by area averaging at these scales.
    ///
    /// PdfCraft patch: an image that did not ask for interpolation and is drawn below its
    /// resolution is shrunk by area averaging (`area_shrink`), not nearest-neighbour, which
    /// broke up the text of scans shown at screen size. Type 3 glyph images keep the nearest
    /// shrink of #624: they are drawn with a frame of their own and never snapped.
    /// PdfCraft patch (#1700): a 1-bit source (an `/ImageMask`, a `/BitsPerComponent 1` image or
    /// a Type 3 glyph's image mask) is line art, where picking the sample under the target
    /// pixel's centre drops a one-pixel stroke whenever the picking grid misses it. Such a
    /// source is area-averaged, Type 3 glyph images included, as poppler and Acrobat draw it.
    fn shrinks_by_area(&self, (x_scale, y_scale): (f32, f32)) -> bool {
        !self.interpolate
            && (x_scale < 1.0 || y_scale < 1.0)
            && (self.one_bit || !self.in_type3_glyph)
            // Wider sources keep #624's bounded nearest-neighbour shrink (`area_shrink` refuses
            // them): skipping them, as a refused shrink at source size would, loses the image.
            && self.size.0.max(self.size.1) <= MAX_RESAMPLING_SOURCE_SIDE
    }
}

/// Craft patch (skipped images): the size `Renderer::draw_image` resamples `image` to when it draws
/// it with `transform`, whose [`image_scales`] are `scales`, and the snapped size and transform if
/// it lands on whole device pixels. `None` if the image is skipped, because neither that size nor
/// the source's, which is kept when the image can't be resampled, fits a pixmap. The last value is
/// whether the source's size is kept for that reason. Allocates nothing, so callers can ask before
/// they allocate the image.
fn raster_plan(
    image: &RasterSource,
    transform: &Affine,
    scales: (f32, f32),
) -> Option<((u32, u32), Option<(u32, u32, Affine)>, bool)> {
    let source = image.size;
    let (x_scale, y_scale) = scales;
    let area = image.shrinks_by_area(scales);
    let shrunk = image_resampling_size(
        source.0,
        source.1,
        image.channels,
        source_byte_len(source.0, source.1, image.channels, MAX_IMAGE_PIXELS)?,
        x_scale,
        y_scale,
        MAX_IMAGE_PIXELS,
        image.interpolate,
    );
    let planned = shrunk.unwrap_or(source);
    // PdfCraft patch: an image that is shrunk (filtered or area-averaged), with its axes along
    // the device's (upright, mirrored or a quarter turn), lands on whole device pixels. It is
    // shrunk once to exactly its snapped device rectangle and drawn 1:1 from the snapped
    // corner. Otherwise the shrunk raster (rounded up to a whole size) is sampled a second time
    // at a fractional scale and offset, which blurs scans and photos (or, by the nearest
    // sampler of a non-interpolated image, drops samples again).
    let snapped = ((image.interpolate || area)
        && (x_scale < 1.0 || y_scale < 1.0)
        && !image.in_type3_glyph
        && planned != source)
        .then(|| snap_minified_image(transform, source, planned))
        .flatten();
    let size = snapped.map_or(planned, |s| (s.0, s.1));
    // PdfCraft patch: an area shrink never enlarges. A side drawn at or above its resolution
    // (an image shrunk across and stretched down, as a 204 × 98 dpi fax is, or a snapped side
    // rounded past its source) keeps its samples and is enlarged by the sampler; the snap
    // then no longer matches, so the full transform places the image.
    let size = if area { (size.0.min(source.0), size.1.min(source.1)) } else { size };

    // The raster this makes: `size`, or the source where the resampling would be refused.
    let channels = if image.alpha { 4 } else { image.channels };
    let data_len = source_byte_len(source.0, source.1, channels, MAX_IMAGE_PIXELS)?;
    let resampled = resampling_byte_len(source, size, channels, data_len, MAX_IMAGE_PIXELS, image.interpolate);
    let raster = if resampled.is_some() { size } else { source };
    let frame = if image.in_type3_glyph { 2 * GLYPH_IMAGE_FRAME } else { 0 };
    image_byte_len(raster.0.checked_add(frame)?, raster.1.checked_add(frame)?, 4, MAX_IMAGE_PIXELS)?;
    Some((size, snapped, shrunk.is_none()))
}

/// Craft patch (skipped images): whether `transform` collapses an image to a line or a point. The
/// interpreter divides an image's matrix by the image's size, and the rounding can leave a matrix
/// with parallel axes a determinant a few units in the last place of its two products away from 0.
/// An image with less area than that is far thinner than a pixel can show, unless its sides are
/// some 10^14 pixels long, where the rasterizer's `f32` coordinates lie millions of pixels apart.
fn is_flat(transform: &Affine) -> bool {
    let [a, b, c, d, _, _] = transform.as_coeffs();
    let (ad, bc) = (a * d, b * c);
    (ad - bc).abs() <= 16.0 * f64::EPSILON * (ad.abs() + bc.abs())
}

/// Craft patch (skipped images): vello_cpu's aliasing threshold for an image and for the clear
/// under it in a knockout group: every pixel its rectangle touches is painted whole.
const IMAGE_ALIASING_THRESHOLD: Option<u8> = Some(1);

#[cfg(test)]
thread_local! {
    /// How many buffers `image_buffer` makes on this thread before it refuses one, if it is to.
    pub(crate) static REFUSED_IMAGE_BUFFER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// PdfCraft patch: allocation failures in image conversion/resampling keep the renderer alive.
fn image_buffer(len: usize) -> Option<Vec<u8>> {
    #[cfg(test)]
    if let Some(before) = REFUSED_IMAGE_BUFFER.get() {
        REFUSED_IMAGE_BUFFER.set(before.checked_sub(1));
        if before == 0 {
            return None;
        }
    }
    let mut out = Vec::new();
    out.try_reserve_exact(len).ok()?;
    Some(out)
}

/// PdfCraft patch: `mask` sampled onto the grid of a `width` × `height` image (no side smaller
/// than the mask's). Each image sample takes the mask sample under its centre or, for a mask that
/// asks for `/Interpolate`, the bilinear blend of the four around it, so the mask's edges stay as
/// smooth as when it was enlarged on its own. `None` for an empty side, an image side smaller than
/// the mask's, or a buffer over the limits.
fn mask_on_image_grid(mask: &LumaData, width: u32, height: u32) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || mask.width == 0 || mask.height == 0 {
        return None;
    }
    let mut out = image_buffer(source_byte_len(width, height, 1, MAX_IMAGE_PIXELS)?)?;
    let columns = grid_axis(mask.width, width, mask.interpolate)?;
    let rows = grid_axis(mask.height, height, mask.interpolate)?;
    let mask_width = mask.width as usize;
    let row = |y: usize| {
        let start = y.checked_mul(mask_width)?;
        mask.data.get(start..start.checked_add(mask_width)?)
    };
    let one = u64::from(GRID_ONE);
    for &(y0, y1, fy) in &rows {
        let (top, bottom, fy) = (row(y0)?, row(y1)?, u64::from(fy));
        for &(x0, x1, fx) in &columns {
            let fx = u64::from(fx);
            let blend = |r: &[u8]| Some(u64::from(*r.get(x0)?) * (one - fx) + u64::from(*r.get(x1)?) * fx);
            // At most 255 × GRID_ONE², so the sum fits in a u64 and the result in a u8.
            let v = (blend(top)? * (one - fy) + blend(bottom)? * fy + one * one / 2) / (one * one);
            out.push(v.min(255) as u8);
        }
    }
    Some(out)
}

/// PdfCraft patch: fixed-point unit of [`grid_axis`]'s blend weights.
const GRID_ONE: u32 = 1 << 16;

/// PdfCraft patch: for each of `dst` samples (`dst >= src`) taken from `src` along one axis, the
/// two source samples it lies between and the weight of the second, in [`GRID_ONE`] units.
/// Centres line up: target `t` lies at `(t + ½)·src/dst − ½` source samples, held to the ends.
/// Without `smooth` both are the nearest sample, so the weight does not matter.
fn grid_axis(src: u32, dst: u32, smooth: bool) -> Option<Vec<(usize, usize, u32)>> {
    if src == 0 || dst < src {
        return None;
    }
    let mut out = Vec::new();
    out.try_reserve_exact(dst as usize).ok()?;
    let last = u64::from(src - 1) << 16;
    for t in 0..dst {
        if !smooth {
            let s = nearest_source_index(src, dst, t);
            out.push((s, s, 0));
            continue;
        }
        // In u128, as `(2t + 1)·src·2^16` can pass 2^64 for a long side; the quotient is at
        // most `src·2^16`, so it fits back in a u64.
        let centre = ((2 * u128::from(t) + 1) * u128::from(src) << 16) / (2 * u128::from(dst));
        let at = u64::try_from(centre).ok()?.saturating_sub(u64::from(GRID_ONE / 2)).min(last);
        let s = (at >> 16) as usize;
        out.push((s, (s + 1).min(src as usize - 1), (at & 0xFFFF) as u32));
    }
    Some(out)
}

/// PdfCraft patch (#624): the source index that PicScale's nearest-neighbour plan copies for
/// destination `index` of `dst` samples taken from `src`. It is the same fixed-point centre
/// sampling as `ResampleNearestPlan`, so these are the samples a nearest resize would copy.
fn nearest_source_index(src: u32, dst: u32, index: u32) -> usize {
    let step = (u64::from(src) << 32) / u64::from(dst);
    ((u64::from(index) * step + (step >> 1)) >> 32) as usize
}

/// PdfCraft patch (#624): nearest-resizes a colour image and its same-sized soft mask straight
/// into premultiplied RGBA of `target` size. Colour and mask come from the same source pixel, so
/// this equals a nearest resize of the expanded RGBA followed by premultiplying each pixel.
fn nearest_premultiplied_rgba(
    color: &ImageData,
    alpha: &[u8],
    source: (u32, u32),
    target: (u32, u32),
) -> Option<Vec<u8>> {
    let (samples, channels) = match color {
        ImageData::Luma(luma) => (luma.data.as_slice(), 1),
        ImageData::Rgb(rgb) => (rgb.data.as_slice(), 3),
    };
    let mut out = image_buffer(image_byte_len(target.0, target.1, 4, MAX_IMAGE_PIXELS)?)?;
    for ty in 0..target.1 {
        let sy = nearest_source_index(source.1, target.1, ty);
        for tx in 0..target.0 {
            let si = sy * source.0 as usize + nearest_source_index(source.0, target.0, tx);
            let [r, g, b] = match samples.get(si * channels..si * channels + channels)? {
                [v] => [*v; 3],
                [r, g, b] => [*r, *g, *b],
                _ => return None,
            };
            let a = *alpha.get(si)?;
            out.extend_from_slice(
                &AlphaColor::from_rgba8(r, g, b, a)
                    .premultiply()
                    .to_rgba8()
                    .to_u8_array(),
            );
        }
    }
    Some(out)
}

/// PdfCraft patch: the shorter side, in samples, from which an image that did not ask for
/// `/Interpolate` is still smoothed when enlarged. A page scanned at 72 dpi is 612 samples wide;
/// icons, QR codes and pixel art are usually far smaller and keep their hard pixels.
const SMOOTHED_IMAGE_SIDE: u32 = 512;

/// PdfCraft patch: the scale above which such an image counts as enlarged. A scan drawn at its own
/// resolution can come out a few ulps above 1 (the scale is an `f32`: a 192 dpi scan on a 2×
/// display at 100%), and sampled bilinearly at a half-pixel offset it blurred by half a pixel.
/// Below 1% nearest-neighbour repeats at most one sample in a hundred.
const SMOOTHED_IMAGE_SCALE: f32 = 1.01;

/// PdfCraft patch: fixed-point unit of [`area_shrink`]'s weights.
const AREA_ONE: u64 = 1 << 16;

/// PdfCraft patch: the source samples target sample `t` covers when `src` samples shrink to `dst`
/// (`dst <= src`), with their weights in [`AREA_ONE`] units. Target `t` spans `[t·src, (t+1)·src)`
/// and source `s` spans `[s·dst, (s+1)·dst)`, both in units of 1/(src·dst) of the axis, so every
/// overlap is exact. The weights are differences of one rounded running sum, so they add up to
/// exactly [`AREA_ONE`] and a flat area keeps its exact value.
fn area_taps(src: u32, dst: u32, t: u32) -> impl Iterator<Item = (usize, u64)> {
    let (src, dst, t) = (u64::from(src), u64::from(dst), u64::from(t));
    // `t < dst <= src <= 2^28` (MAX_IMAGE_PIXELS), so every product below fits in a u64.
    let (lo, hi) = (t * src, (t + 1) * src);
    let fixed = move |x: u64| (x * AREA_ONE + src / 2) / src;
    (lo / dst..hi.div_ceil(dst)).map(move |s| {
        let from = (s * dst).max(lo) - lo;
        let to = ((s + 1) * dst).min(hi) - lo;
        (s as usize, fixed(to) - fixed(from))
    })
}

/// PdfCraft patch: [`area_taps`] of every target sample of one axis, worked out once: for each
/// target, the first source sample it covers and the weights of the samples from there on (the
/// samples a target covers are consecutive). There are at most `src + dst` taps in all.
struct AreaAxis {
    first: Vec<usize>,
    /// Where each target's weights start in `weights`, and where the last one's end.
    offsets: Vec<usize>,
    weights: Vec<u32>,
}

impl AreaAxis {
    fn new(src: u32, dst: u32) -> Option<Self> {
        let n = dst as usize;
        let (mut first, mut offsets, mut weights) = (Vec::new(), Vec::new(), Vec::new());
        first.try_reserve_exact(n).ok()?;
        offsets.try_reserve_exact(n.checked_add(1)?).ok()?;
        weights.try_reserve_exact((src as usize).checked_add(n.checked_mul(2)?)?).ok()?;
        offsets.push(0);
        for t in 0..dst {
            let mut start = None;
            for (s, w) in area_taps(src, dst, t) {
                start.get_or_insert(s);
                // A weight is at most AREA_ONE, so it fits in a u32.
                weights.push(w as u32);
            }
            first.push(start?);
            offsets.push(weights.len());
        }
        Some(Self { first, offsets, weights })
    }

    /// Target `t`'s first source sample and its weights.
    fn get(&self, t: usize) -> Option<(usize, &[u32])> {
        let (lo, hi) = (*self.offsets.get(t)?, *self.offsets.get(t.checked_add(1)?)?);
        Some((*self.first.get(t)?, self.weights.get(lo..hi)?))
    }
}

/// PdfCraft patch: shrinks `N`-channel samples from `source` to `target` (no side larger than its
/// source side) by area averaging: each target sample is the mean of the source it covers,
/// weighted by how much of it it covers. Nothing is invented between samples, which is what
/// `/Interpolate` governs (ISO 32000-2 §8.9.5.3, for images drawn above their resolution), and
/// nothing is dropped: nearest-neighbour keeps one sample in N per axis, so a scan shown at screen
/// size lost the strokes of its text. Premultiplied input stays premultiplied. `None` if nothing
/// shrinks, the sizes don't fit or a buffer cannot be allocated.
fn area_shrink<const N: usize>(data: &[u8], source: (u32, u32), target: (u32, u32)) -> Option<Vec<u8>> {
    if data.len() != source_byte_len(source.0, source.1, N, MAX_IMAGE_PIXELS)? {
        return None;
    }
    let row_len = (source.0 as usize).checked_mul(N)?;
    area_shrink_rows::<N>(source, target, |s, row| {
        let start = s.checked_mul(row_len)?;
        row.copy_from_slice(data.get(start..start.checked_add(row_len)?)?);
        Some(())
    })
}

/// PdfCraft patch: [`area_shrink`] of a colour image under its same-size soft mask (a stencil's
/// ink under the stencil, or an image under a mask sampled onto its grid), premultiplied a source
/// row at a time as it is averaged. The result equals premultiplying the expanded RGBA and
/// shrinking that, without building it: a 10718 × 13701 stencil shown at page size peaked at
/// 1.16 GB with the full-resolution RGBA, which is 587 MB.
fn area_shrink_premultiplied(
    color: &ImageData,
    alpha: &[u8],
    source: (u32, u32),
    target: (u32, u32),
) -> Option<Vec<u8>> {
    let (samples, channels) = match color {
        ImageData::Luma(luma) => (luma.data.as_slice(), 1),
        ImageData::Rgb(rgb) => (rgb.data.as_slice(), 3),
    };
    if samples.len() != source_byte_len(source.0, source.1, channels, MAX_IMAGE_PIXELS)?
        || alpha.len() != source_byte_len(source.0, source.1, 1, MAX_IMAGE_PIXELS)?
    {
        return None;
    }
    let width = source.0 as usize;
    area_shrink_rows::<4>(source, target, |s, row| {
        let start = s.checked_mul(width)?;
        let end = start.checked_add(width)?;
        let colors = samples.get(start.checked_mul(channels)?..end.checked_mul(channels)?)?;
        let alphas = alpha.get(start..end)?;
        for ((out, px), a) in row.chunks_exact_mut(4).zip(colors.chunks_exact(channels)).zip(alphas) {
            let [r, g, b] = match px {
                [v] => [*v; 3],
                [r, g, b] => [*r, *g, *b],
                _ => return None,
            };
            out.copy_from_slice(&AlphaColor::from_rgba8(r, g, b, *a).premultiply().to_rgba8().to_u8_array());
        }
        Some(())
    })
}

/// PdfCraft patch: the area shrink behind [`area_shrink`], reading source row `s` through
/// `read_row(s, row)` into a buffer of one row. Each target row averages the source rows it
/// covers, and that row is shrunk across at once with taps worked out once per image, so work
/// memory is one source row of samples, one of `u32` accumulators, one shrunk row and the
/// horizontal taps (at most `sw + 2 × tw`): never the image. A side over
/// `MAX_RESAMPLING_SOURCE_SIDE` is refused, so none of it exceeds a few times one source row.
fn area_shrink_rows<const N: usize>(
    source: (u32, u32),
    target: (u32, u32),
    mut read_row: impl FnMut(usize, &mut [u8]) -> Option<()>,
) -> Option<Vec<u8>> {
    let ((sw, sh), (tw, th)) = (source, target);
    // A side over MAX_RESAMPLING_SOURCE_SIDE would make the accumulator row and the tap table
    // several times larger than the samples (a 2^27 × 2 image of zeros is a tiny file).
    if tw == 0
        || th == 0
        || tw > sw
        || th > sh
        || (tw, th) == (sw, sh)
        || sw > MAX_RESAMPLING_SOURCE_SIDE
        || sh > MAX_RESAMPLING_SOURCE_SIDE
    {
        return None;
    }
    let row_len = (sw as usize).checked_mul(N)?;
    let zeroed = |len: usize| {
        let mut v = image_buffer(len)?;
        v.resize(len, 0);
        Some(v)
    };
    let (mut source_row, mut shrunk_row) = (zeroed(row_len)?, image_buffer(row_len)?);
    let mut acc: Vec<u32> = Vec::new();
    acc.try_reserve_exact(row_len).ok()?;
    acc.resize(row_len, 0);
    // The taps depend only on the widths, so they are worked out once, not again for each row.
    let taps = if tw == sw { None } else { Some(AreaAxis::new(sw, tw)?) };
    let out_len = match taps {
        None => source_byte_len(tw, th, N, MAX_IMAGE_PIXELS)?,
        Some(_) => image_byte_len(tw, th, N, MAX_IMAGE_PIXELS)?,
    };
    let mut out = image_buffer(out_len)?;
    // Weights sum to AREA_ONE (2^16) and samples are at most 255, so every sum fits in a u32.
    let round = |acc: u32| ((acc + (AREA_ONE as u32) / 2) >> 16).min(255) as u8;
    // The last source row read: neighbouring target rows share the row on their boundary.
    let mut loaded = None;
    for t in 0..th {
        // Vertical: the whole source rows target row `t` covers, averaged.
        let row: &[u8] = if th == sh {
            read_row(t as usize, &mut source_row)?;
            &source_row
        } else {
            acc.fill(0);
            for (s, w) in area_taps(sh, th, t) {
                if loaded != Some(s) {
                    read_row(s, &mut source_row)?;
                    loaded = Some(s);
                }
                // A weight is at most AREA_ONE, so it fits in a u32.
                let w = w as u32;
                for (a, v) in acc.iter_mut().zip(&source_row) {
                    *a += w * u32::from(*v);
                }
            }
            shrunk_row.clear();
            shrunk_row.extend(acc.iter().map(|a| round(*a)));
            &shrunk_row
        };
        // Horizontal: that row shrunk to `tw` samples.
        let Some(taps) = &taps else {
            out.extend_from_slice(row);
            continue;
        };
        for x in 0..tw as usize {
            let (first, weights) = taps.get(x)?;
            let samples = row.get(first * N..(first + weights.len()) * N)?;
            let mut acc = [0_u32; N];
            for (w, px) in weights.iter().zip(samples.chunks_exact(N)) {
                for (a, v) in acc.iter_mut().zip(px) {
                    *a += w * u32::from(*v);
                }
            }
            out.extend(acc.map(round));
        }
    }
    Some(out)
}

/// PdfCraft patch: [`area_shrink`] for an image's pixel format. If it cannot run, the image keeps
/// its source resolution, as when [`Renderer::resize_image_data`] fails.
fn area_resize(
    data: Vec<u8>,
    source: (u32, u32),
    target: (u32, u32),
    format: ImagePixelFormat,
) -> (Vec<u8>, u32, u32) {
    let shrunk = match format {
        ImagePixelFormat::Luma => area_shrink::<1>(&data, source, target),
        ImagePixelFormat::Rgb => area_shrink::<3>(&data, source, target),
        ImagePixelFormat::Rgba => area_shrink::<4>(&data, source, target),
    };
    match shrunk {
        Some(out) => (out, target.0, target.1),
        None => {
            log::warn!(
                "Image area shrink failed or exceeded its buffer limit; falling back to source data"
            );
            (data, source.0, source.1)
        }
    }
}

/// PdfCraft patch: premultiplies straight RGBA samples in place.
fn premultiply_rgba(rgba: &mut [u8]) {
    let (chunks, _) = rgba.as_chunks_mut::<4>();
    for chunk in chunks {
        let [r, g, b, a] = *chunk;
        *chunk = AlphaColor::from_rgba8(r, g, b, a)
            .premultiply()
            .to_rgba8()
            .to_u8_array();
    }
}

/// PdfCraft patch: most pieces one dashed stroke may be cut into. Stroke expansion keeps every
/// dash, so a pattern that is tiny next to its path asks for billions: a fuzzed `/D [[11] 0]` on
/// a line from x = 92234775807 allocated over 5 GB, and `[0.000001] 0 d` on a 20 pt line over
/// 10 GB. Measured in release builds: a stroke cut into 250,000 pieces renders in about 16 ms and
/// 75 MB at its peak (a million took 80 ms and 290 MB). Dotted and dashed lines in real documents
/// stay far below this.
const MAX_DASHES_PER_STROKE: f64 = 250_000.0;

/// PdfCraft patch: a dash pattern whose period is shorter than this many device pixels, in every
/// direction, is drawn solid. Its dashes and gaps are a small fraction of a pixel, so stroke
/// expansion would cut each pixel of the line into dozens of pieces only for the rasterizer to
/// average them again: a plan with 157,000 short strokes dashed `[.001 .001] 0 d` (a period of
/// 0.0027 px at 96 dpi) spent over 17 s on it. PDFium and MuPDF draw such a pattern solid
/// (PDFium below about 0.1 px, MuPDF below about 0.5 px); at 0.1 px and above it is dashed as
/// before.
const SOLID_DASH_PERIOD_PX: f64 = 0.1;

/// PdfCraft patch (35): the least `transform` lengthens any vector, its smallest singular value:
/// `|det| / s` with `s` the largest, `sqrt((F + sqrt(F² - 4 det²)) / 2)` and `F` the sum of the
/// squared coefficients of its linear part. 0 for a singular matrix, NaN or 0 when the
/// coefficients overflow or one is NaN; the caller then keeps its 0.01 floor.
fn smallest_stretch(transform: &Affine) -> f64 {
    let [a, b, c, d, _, _] = transform.as_coeffs();
    let sum_sq = a * a + b * b + c * c + d * d;
    let det = (a * d - b * c).abs();
    let disc = (sum_sq * sum_sq - 4.0 * det * det).max(0.0);
    let largest = ((sum_sq + disc.sqrt()) / 2.0).sqrt();
    if largest > 0.0 { det / largest } else { 0.0 }
}

/// PdfCraft patch: the dash pattern to stroke `path` with under `transform` (user space to
/// device pixels). Empty (a solid line) when the pattern is invalid, when its period is under
/// [`SOLID_DASH_PERIOD_PX`] device pixels, or when it could cut the path into more than
/// [`MAX_DASHES_PER_STROKE`] pieces. ISO 32000-2 §8.4.3.6 requires nonnegative entries that are
/// not all zero; a pattern whose period isn't positive (`[-1 -1] 0 d`) made kurbo's search for
/// the starting dash loop for ever.
fn usable_dash_pattern(path: &BezPath, dashes: &[f32], transform: &Affine) -> Vec<f64> {
    if dashes.iter().any(|d| !d.is_finite() || *d < 0.0) {
        return Vec::new();
    }
    let sum: f64 = dashes.iter().map(|d| f64::from(*d)).sum();
    // kurbo repeats an odd-length pattern once, as SVG does, so a period covers it twice.
    let (period, per_period) = if dashes.len() % 2 == 1 {
        (2.0 * sum, dashes.len().saturating_mul(2))
    } else {
        (sum, dashes.len())
    };
    if !period.is_finite() || period <= 0.0 {
        return Vec::new();
    }
    // The longest a user-space period can be on the device, whatever the path's direction; a
    // NaN (from a non-finite transform) fails the comparison and is drawn solid too.
    let device_period = period * largest_stretch(transform);
    if !(device_period >= SOLID_DASH_PERIOD_PX) {
        return Vec::new();
    }
    let (length, restarts) = control_polygon_length(path);
    // kurbo restarts the pattern at every subpath and after every `ClosePath`, so each restart
    // can begin up to a whole period of pieces however short its segment is.
    let pieces = (length / period + restarts as f64) * per_period as f64;
    if !pieces.is_finite() || pieces > MAX_DASHES_PER_STROKE {
        return Vec::new();
    }
    dashes.iter().map(|d| f64::from(*d)).collect()
}

/// PdfCraft patch: the most `transform` lengthens any vector, its largest singular value:
/// `sqrt((F + sqrt(F² - 4 det²)) / 2)` with `F` the sum of the squared coefficients of its linear
/// part. Infinite when they overflow, NaN when one is NaN.
fn largest_stretch(transform: &Affine) -> f64 {
    let [a, b, c, d, _, _] = transform.as_coeffs();
    let sum_sq = a * a + b * b + c * c + d * d;
    let det = a * d - b * c;
    // Rounding can leave the discriminant a hair below zero for a uniform scale; `max` also
    // turns an `inf - inf` NaN into 0, leaving `sum_sq` (infinite) to decide.
    let disc = (sum_sq * sum_sq - 4.0 * det * det).max(0.0);
    ((sum_sq + disc.sqrt()) / 2.0).sqrt()
}

/// PdfCraft patch: the length of `path`'s control polygon, which a curve never exceeds, and how
/// many times kurbo restarts a dash pattern along it (each `MoveTo` and `ClosePath`).
fn control_polygon_length(path: &BezPath) -> (f64, usize) {
    let (mut length, mut restarts) = (0.0, 0usize);
    let (mut start, mut last) = (Point::ORIGIN, Point::ORIGIN);
    for el in path.elements() {
        match *el {
            kurbo::PathEl::MoveTo(p) => {
                (start, last) = (p, p);
                restarts = restarts.saturating_add(1);
            }
            kurbo::PathEl::LineTo(p) => {
                length += last.distance(p);
                last = p;
            }
            kurbo::PathEl::QuadTo(c, p) => {
                length += last.distance(c) + c.distance(p);
                last = p;
            }
            kurbo::PathEl::CurveTo(c1, c2, p) => {
                length += last.distance(c1) + c1.distance(c2) + c2.distance(p);
                last = p;
            }
            kurbo::PathEl::ClosePath => {
                length += last.distance(start);
                last = start;
                restarts = restarts.saturating_add(1);
            }
        }
    }
    (length, restarts)
}

/// PdfCraft patch: how far, in user space, drawing may place geometry outside a path's exact
/// outline. vello expands strokes to a tolerance of at most 0.25 user units (`TOL / max(|a|, |d|,
/// 1)` in vello_common's `flatten::stroke`), and kurbo approximates round joins and caps to 1e-3.
/// Fills are flattened into chords, which stay inside the outline's bounds.
const DRAW_SLACK: f64 = 0.5;

/// PdfCraft patch: previews skip images below this target area in device pixels: redrawing
/// them at full detail costs a decode and a resample each for pixels nobody can see.
const PREVIEW_MIN_IMAGE_AREA: u32 = 16;

thread_local! {
    /// PdfCraft patch: whether [`may_paint_canvas`] may skip paths on this thread. Turned off
    /// only by PdfCraft's regression test, which renders each tile with and without skipping.
    static SKIP_OFFSCREEN_PATHS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// PdfCraft patch: exported for its regression test (see [`SKIP_OFFSCREEN_PATHS`]).
#[doc(hidden)]
pub fn set_skip_offscreen_paths(skip: bool) {
    SKIP_OFFSCREEN_PATHS.with(|s| s.set(skip));
}

/// PdfCraft patch (30): what the renders on this thread have drawn offscreen, for tests that check
/// a page's cost by counting rather than by timing it (see [`offscreen_draws`]).
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OffscreenDraws {
    /// Tiling pattern cells drawn; a cell taken from `tiling_cells` isn't drawn again.
    pub tiling_cells: u64,
    /// The pixels of every pixmap drawn offscreen: tiling cells, masks, groups and the like.
    pub pixels: u64,
}

thread_local! {
    /// PdfCraft patch (30): see [`OffscreenDraws`].
    static OFFSCREEN_DRAWS: std::cell::Cell<OffscreenDraws> =
        const { std::cell::Cell::new(OffscreenDraws { tiling_cells: 0, pixels: 0 }) };
}

/// PdfCraft patch (30): exported for its regression tests (see [`OffscreenDraws`]). The counts
/// only grow; a test takes the difference across a render.
#[doc(hidden)]
pub fn offscreen_draws() -> OffscreenDraws {
    OFFSCREEN_DRAWS
        .try_with(std::cell::Cell::get)
        .unwrap_or_default()
}

thread_local! {
    /// PdfCraft patch (34): see [`paths_drawn`].
    static PATHS_DRAWN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// PdfCraft patch (34): the paths (not glyphs) the renders on this thread were asked to fill or
/// stroke, in every scene (the page, soft masks, tiling cells and the like), for tests that check
/// how much of a page was drawn by counting rather than by timing it. The count only grows; a test takes
/// the difference across a render.
#[doc(hidden)]
pub fn paths_drawn() -> u64 {
    PATHS_DRAWN.try_with(std::cell::Cell::get).unwrap_or_default()
}

/// PdfCraft patch (34): coverage values a scene may hold however small its canvas. Every path's
/// coverage stays in memory until the scene is rasterized, about three bytes a value with its
/// strips and tile commands, so this keeps a scene to about 200 MB: forms that draw the next form
/// twice, twenty deep (PDFBOX-5415), filled the 2^31 values a strip can index and peaked at
/// 5.4 GB. Of 5,157 corpus pages (PDFBox issue attachments and pdf.js test files) rendered at
/// 96 dpi, the most any used was 32.6 million, and half used under 44,000.
pub(crate) const MIN_COVERAGE_BUDGET: usize = 1 << 26;

/// PdfCraft patch (34): coverage values a scene may hold for each pixel of its canvas, when that
/// is more than [`MIN_COVERAGE_BUDGET`]. The 5,157 pages used at most 17.9 a pixel (34 used
/// over 2, half under 0.09), and each stayed under a third of its budget; the heaviest uses two
/// fifths of it at 72 dpi. Coverage grows more slowly than the canvas: five of the heaviest a
/// pixel, drawn again at 600 dpi, used at most 2.6.
pub(crate) const COVERAGE_PER_PIXEL: usize = 16;

/// PdfCraft patch (34): the coverage values a `width` × `height` scene may hold before later
/// paths are left out (vello_cpu patch 1, never more than the 2^31 a strip indexes), and the
/// interpreter stops drawing (`Device::out_of_room`, hayro-interpret patch 112).
#[doc(hidden)]
pub fn coverage_budget(width: u16, height: u16) -> usize {
    usize::from(width)
        .saturating_mul(usize::from(height))
        .saturating_mul(COVERAGE_PER_PIXEL)
        .max(min_coverage_budget())
}

#[cfg(test)]
thread_local! {
    /// The floor [`coverage_budget`] uses on this thread in place of [`MIN_COVERAGE_BUDGET`],
    /// when set: tests lower it so that a page reaches its budget in a fraction of the paths an
    /// unoptimised build would take minutes over.
    pub(crate) static TEST_COVERAGE_FLOOR: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// [`MIN_COVERAGE_BUDGET`], or the floor a test set on this thread.
fn min_coverage_budget() -> usize {
    #[cfg(test)]
    if let Some(floor) = TEST_COVERAGE_FLOOR.with(std::cell::Cell::get) {
        return floor;
    }
    MIN_COVERAGE_BUDGET
}

/// PdfCraft patch (34): a render context for a `width` × `height` scene, kept to its
/// [`coverage_budget`]. The page and every scene drawn apart from it (soft masks, image alpha
/// masks, tiling cells, ink passes) are made here.
fn budgeted_context(width: u16, height: u16, settings: RenderSettings) -> RenderContext {
    let mut ctx = RenderContext::new_with(width, height, settings);
    ctx.set_max_coverage(coverage_budget(width, height));
    ctx
}

/// PdfCraft patch (30): a `width` × `height` pixmap to draw offscreen, counted in
/// [`OffscreenDraws`]. Every pixmap the renderer renders into, besides the page, is made here.
fn offscreen_pixmap(width: u16, height: u16, tiling_cell: bool) -> Pixmap {
    // Gone only while the thread exits, when there is nothing left to count for.
    let _ = OFFSCREEN_DRAWS.try_with(|draws| {
        let mut counts = draws.get();
        counts.pixels = counts
            .pixels
            .saturating_add(u64::from(width) * u64::from(height));
        counts.tiling_cells = counts.tiling_cells.saturating_add(u64::from(tiling_cell));
        draws.set(counts);
    });
    Pixmap::new(width, height)
}

/// PdfCraft patch: whether a device-space box can paint a pixel of a `width` × `height`
/// canvas. A box whose bounds miss the canvas is skipped without changing a pixel.
/// Bounds that aren't finite are drawn as before.
fn paints_canvas(device: Rect, width: u16, height: u16) -> bool {
    if !SKIP_OFFSCREEN_PATHS.with(std::cell::Cell::get) {
        return true;
    }
    let finite = [device.x0, device.y0, device.x1, device.y1]
        .iter()
        .all(|v| v.is_finite());
    !finite
        || (device.x0 < f64::from(width)
            && device.x1 > 0.0
            && device.y0 < f64::from(height)
            && device.y1 > 0.0)
}

/// PdfCraft patch: whether a path drawn with `transform` can paint a pixel of a `width` ×
/// `height` canvas. `reach` is how far its paint extends beyond the path, in user space: 0 for a
/// fill; for a stroke, half its width times the larger of its miter limit (kurbo draws a miter
/// only when its tip is within `limit × width / 2` of the vertex) and √2 (square caps). The box
/// of the path's points and control points (a curve stays inside their hull) grown by that and
/// [`DRAW_SLACK`], mapped to the device and grown by 2 pixels for antialiasing, contains
/// everything it paints: a path whose box misses the canvas is skipped without changing a pixel,
/// so a tile of a large page no longer strokes and fills every path on the page. Bounds that
/// aren't finite (an empty path) are drawn as before.
fn may_paint_canvas(
    path: &BezPath,
    transform: Affine,
    reach: f64,
    width: u16,
    height: u16,
) -> bool {
    let mut points = Rect::new(
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    let mut add = |p: Point| points = points.union_pt(p);
    for el in path.elements() {
        match *el {
            kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) => add(p),
            kurbo::PathEl::QuadTo(c, p) => {
                add(c);
                add(p);
            }
            kurbo::PathEl::CurveTo(c1, c2, p) => {
                add(c1);
                add(c2);
                add(p);
            }
            kurbo::PathEl::ClosePath => {}
        }
    }
    let grow = reach + DRAW_SLACK;
    let device = transform
        .transform_rect_bbox(points.inflate(grow, grow))
        .inflate(2.0, 2.0);
    paints_canvas(device, width, height)
}

/// PdfCraft patch: whether a `rect` drawn with `transform` can paint a pixel of a `width` ×
/// `height` canvas. Used for images: decoded data can only shrink against the stream-size box
/// (subsampled `scale_factors`), so the box over-approximates what is drawn and skipping it
/// never changes a pixel, while a tile of an image-heavy page no longer decodes, resamples and
/// rasterizes every image on the page.
fn may_paint_rect(rect: Rect, transform: Affine, width: u16, height: u16) -> bool {
    let device = transform
        .transform_rect_bbox(rect.inflate(DRAW_SLACK, DRAW_SLACK))
        .inflate(2.0, 2.0);
    paints_canvas(device, width, height)
}

/// PdfCraft patch (35): how far along the matrix's largest stretch, in device pixels, the
/// one-pixel stroke minimum may reach and still be kept after the cap on very wide strokes (see
/// `set_stroke_properties`): a 1,000,000 : 1 matrix keeps it, one that all but collapses an axis
/// keeps the cap.
const MAX_MINIMUM_REACH: f32 = 4_194_304.0;

/// PdfCraft patch (36): how far, in device pixels, a clip rectangle's edge may stray from a
/// pixel boundary, or its sides from the device axes, and still count as on it: a 256th of a
/// pixel, less than one step of 8-bit coverage, so treating it as on the boundary changes no
/// pixel that anti-aliasing would have drawn, while rounding noise in the matrix (an edge at
/// 100.000001) does not claim a whole extra row of pixels.
const CLIP_EDGE_SLACK: f64 = 1.0 / 256.0;

/// PdfCraft patch (36): the whole-pixel device rectangle a clip path that is an axis-aligned
/// rectangle in device space clips to, or `None` for any other path (or non-finite geometry).
/// ISO 32000-2 §10.7.4: "the clipping region consists of the set of pixels that would be included
/// by a fill operation", and a fill includes "any pixel whose half-open square region intersects
/// the shape, no matter how small the intersection is", so every pixel the rectangle reaches
/// into is wholly inside the clip. With the clip's edge anti-aliased instead, what was painted
/// inside was cut to a fraction of each edge pixel and what lay under it showed through: a photo
/// set as strips, each under its own `re W n`, had a light line at every boundary between strips
/// (coverages of 0.3 and 0.7 leave 0.21 of the paper), and a shading clipped to a box filled
/// underneath left the fill's colour as a frame. Only rectangles snap: a turned or curved clip
/// keeps its anti-aliased edge, as no set of whole pixels matches it.
fn pixel_clip_rect(path: &BezPath) -> Option<Rect> {
    let elements = path.elements();
    let mut points: Vec<Point> = Vec::with_capacity(5);
    for (i, el) in elements.iter().enumerate() {
        match el {
            kurbo::PathEl::MoveTo(p) if i == 0 => points.push(*p),
            kurbo::PathEl::LineTo(p) if i > 0 => points.push(*p),
            // Closing ends the path: anything after it is a second subpath.
            kurbo::PathEl::ClosePath if i > 0 && i + 1 == elements.len() => {}
            _ => return None,
        }
        if points.len() > 5 {
            return None;
        }
    }
    if !points.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
        return None;
    }
    let near = |a: f64, b: f64| (a - b).abs() <= CLIP_EDGE_SLACK;
    // A fifth point back at the start closes the rectangle as `h` does.
    if points.len() == 5 {
        let (first, last) = (points.first()?, points.last()?);
        if !(near(first.x, last.x) && near(first.y, last.y)) {
            return None;
        }
        points.pop();
    }
    let corners: [Point; 4] = points.try_into().ok()?;
    let bounds = path.bounding_box();
    // A point encloses nothing and touches no pixel's interior: it keeps clipping everything
    // away, as it did (and does in PDFium and MuPDF). A line is widened to an area before it
    // gets here (hayro-interpret's `degenerate_fill_area`).
    if bounds.width() == 0.0 && bounds.height() == 0.0 {
        return None;
    }
    // Each side runs along an axis and each point sits on a corner of the bounding box: a
    // different corner each, every side joining two neighbouring corners, so the four sides go
    // round the box. Corners alone are not enough: `10 10 m 100 10 l 10 10 l 10 100 l h` sits on
    // three of them and runs along the axes, but its two lines retrace themselves and enclose
    // nothing, so it must not clip to its bounding box. Each point's corner is the bound it is
    // nearer on each axis, which tells apart the sides of a rectangle thinner than the slack.
    let corner = |p: &Point| {
        let right = (p.x - bounds.x0).abs() > (p.x - bounds.x1).abs();
        let top = (p.y - bounds.y0).abs() > (p.y - bounds.y1).abs();
        u8::from(right) | (u8::from(top) << 1)
    };
    let mut seen = 0u8;
    for (i, p) in corners.iter().enumerate() {
        let q = corners.get((i + 1) % 4)?;
        if !(near(p.x, q.x) || near(p.y, q.y)) {
            return None;
        }
        let on_x = near(p.x, bounds.x0) || near(p.x, bounds.x1);
        let on_y = near(p.y, bounds.y0) || near(p.y, bounds.y1);
        if !(on_x && on_y) {
            return None;
        }
        // Neighbouring corners differ on exactly one axis.
        if (corner(p) ^ corner(q)).count_ones() != 1 {
            return None;
        }
        seen |= 1 << corner(p);
    }
    if seen != 0b1111 {
        return None;
    }
    // Every pixel the rectangle reaches into by more than the slack. A rectangle thinner than
    // the slack still marks a pixel (§10.7.4, EXAMPLE): the one holding its middle, by the
    // half-open rule, so a line on a pixel boundary marks the pixel after it.
    let span = |lo: f64, hi: f64| {
        let (a, b) = ((lo + CLIP_EDGE_SLACK).floor(), (hi - CLIP_EDGE_SLACK).ceil());
        if b > a {
            (a, b)
        } else {
            let c = (lo / 2.0 + hi / 2.0).floor();
            (c, c + 1.0)
        }
    };
    let (x0, x1) = span(bounds.x0, bounds.x1);
    let (y0, y1) = span(bounds.y0, bounds.y1);
    Some(Rect::new(x0, y0, x1, y1))
}

/// PdfCraft patch: how far, in device pixels, the terms [`snap_minified_image`] drops may move an
/// image's far edges: a hundredth of a pixel, which no edge shows. Rounding noise in a turned or
/// scaled matrix stays far below it.
const SNAP_SKEW: f64 = 0.01;

/// PdfCraft patch: the whole-pixel device rectangle of a shrunk image whose axes lie along the
/// device's, as `(width, height, transform)`: the size to shrink it to (along its own axes) and
/// the transform that draws that raster 1:1, one source-axis step a whole device pixel. Upright,
/// mirrored and quarter-turned images all qualify, so a page under `/Rotate` (or an image placed
/// turned) is drawn as sharply as upright (#5530). `transform` maps source pixels to device
/// pixels and `planned` is the size [`image_resampling_size`] chose; `None` (draw as before) for
/// skewed or freely rotated images, non-finite geometry, or a snapped size that strays more than
/// a pixel from `planned` (so the memory budget that size passed still holds). An image counts
/// as axis-aligned when the terms the snap drops move its far edges by at most [`SNAP_SKEW`]: a
/// tolerance on the coefficients alone let a slight skew of a very wide image through, though it
/// moved the far edge by more than a pixel.
fn snap_minified_image(
    transform: &Affine,
    source: (u32, u32),
    planned: (u32, u32),
) -> Option<(u32, u32, Affine)> {
    let [a, b, c, d, e, f] = transform.as_coeffs();
    // Halves round up, not away from zero: a tile's origin moves edges by whole pixels, and only
    // then do they snap where the whole page snaps them (-2.5 must go to -2 as 2.5 goes to 3).
    let snap = |v: f64| (v + 0.5).floor();
    // The device span of a source edge from `origin` across `side` samples of `scale`, rounded.
    let edge = |origin: f64, scale: f64, side: u32| {
        let (p, q) = (snap(origin), snap(origin + scale * f64::from(side)));
        let (lo, hi) = (p.min(q), p.max(q));
        (hi - lo >= 1.0 && lo.abs() < 1e6 && hi.abs() < 1e6).then_some((lo, hi))
    };
    // Along an axis drawn backwards (negative scale), the raster starts at the span's far end.
    let start = |scale: f64, (lo, hi): (f64, f64)| if scale > 0.0 { lo } else { hi };
    let step = |scale: f64| if scale > 0.0 { 1.0 } else { -1.0 };
    // How far a dropped term moves the image's far edge: `scale` across `side` source samples.
    let negligible = |scale: f64, side: u32| (scale * f64::from(side)).abs() <= SNAP_SKEW;
    let (width, height) = source;
    // Source x along device x, source y along device y (upright or mirrored), or a quarter turn:
    // source x along device y, source y along device x.
    let (w, h, draw) = if negligible(b, width) && negligible(c, height) {
        let (x, y) = (edge(e, a, source.0)?, edge(f, d, source.1)?);
        // Bounded by the 1e6 check above, so the casts cannot saturate.
        let (w, h) = ((x.1 - x.0) as u32, (y.1 - y.0) as u32);
        (w, h, Affine::new([step(a), 0.0, 0.0, step(d), start(a, x), start(d, y)]))
    } else if negligible(a, width) && negligible(d, height) {
        let (x, y) = (edge(e, c, source.1)?, edge(f, b, source.0)?);
        let (w, h) = ((y.1 - y.0) as u32, (x.1 - x.0) as u32);
        (w, h, Affine::new([0.0, step(b), step(c), 0.0, start(c, x), start(b, y)]))
    } else {
        return None;
    };
    (w.abs_diff(planned.0) <= 1 && h.abs_diff(planned.1) <= 1).then_some((w, h, draw))
}

/// PdfCraft patch (19): what `Renderer::set_paint` found out: the clip path to apply while
/// painting (if any), or that the paint touches no pixel of the canvas, so the caller skips
/// the fill or stroke (a mesh shading whose triangles all lie outside the path or canvas).
#[must_use]
enum PaintSetup {
    Clip(Option<BezPath>),
    Nothing,
}

/// PdfCraft patch (27): the most device pixels of a group blended in CMYK at once (2^24, a 4096 ×
/// 4096 square). Each costs about 16 bytes while its band is blended (two pass canvases, its
/// tints and their RGB); a larger group is blended in bands of whole rows under it, and only
/// the finished group, 4 bytes a pixel, is kept whole. Before, a larger group was blended in RGB
/// instead: a page enlarged to 11 x 17 in for Print as image at 600 dpi drew the X's of a print
/// test file's CMYK blend patches when one group covered most of it.
const MAX_CMYK_GROUP_PIXELS: u64 = 1 << 24;

thread_local! {
    /// PdfCraft patch (27): the band size [`MAX_CMYK_GROUP_PIXELS`] sets, on this thread. Only
    /// PdfCraft's regression test lowers it, to blend a small page's groups in many bands.
    static CMYK_BAND_PIXELS: std::cell::Cell<u64> = const { std::cell::Cell::new(MAX_CMYK_GROUP_PIXELS) };
}

/// PdfCraft patch (27): exported for its regression test (see [`CMYK_BAND_PIXELS`]); `None`
/// restores [`MAX_CMYK_GROUP_PIXELS`].
#[doc(hidden)]
pub fn set_cmyk_band_pixels(pixels: Option<u64>) {
    CMYK_BAND_PIXELS.with(|p| p.set(pixels.unwrap_or(MAX_CMYK_GROUP_PIXELS).max(1)));
}

pub(crate) struct Renderer {
    pub(crate) ctx: RenderContext,
    /// PdfCraft patch: when set, solid text and line-art paint colours are remapped
    /// while rendering (the "reading colours" view setting).
    color_replacement: Option<ColorReplacement>,
    /// PdfCraft patch (17): while the page's annotations are being drawn, paints keep their
    /// colours — reading colours replace document colours, never annotation colours.
    in_annotations: bool,
    /// PdfCraft patch (22): one entry per transparency group pushed, whether it is a knockout
    /// group (`Device::set_knockout`).
    knockout: Vec<bool>,
    /// PdfCraft patch (22): inside a knockout erase pass (`Device::begin_knockout_erase`), and
    /// how many transparency groups were skipped in it (nothing is layered while erasing).
    erasing: bool,
    erase_groups: usize,
    /// PdfCraft patch (26): the knockout groups drawn in blend-mode passes
    /// (`Device::begin_knockout_pass`), innermost last.
    knockout_passes: Vec<KnockoutPass>,
    /// Craft patch (skipped images): what `Device::knockout_image` prepared for the `draw_image`
    /// call that follows it, `Some(None)` for an image that is left out. The draw takes it, so the
    /// clear and the draw agree on whether the image could be prepared.
    prepared_image: Option<Option<PreparedImage>>,
    /// Craft patch (skipped images): one entry per group that is an element of a knockout group,
    /// from its erase pass until it is drawn, innermost last.
    erased_images: Vec<ErasedImages>,
    /// Craft patch (skipped images): the images of the knockout group that is drawn in blend-mode
    /// passes, when no group around it had an erase pass.
    pass_images: Option<PassImages>,
    /// Craft patch (skipped images): the raster images whose kept resolution was logged. The passes
    /// of a knockout group draw an image several times, and it is logged once. A stencil is logged
    /// each time it is drawn.
    logged_kept_images: HashSet<ImagePlacement>,
    pub(crate) inside_pattern: bool,
    /// Soft masks drawn during this render. PdfCraft note: it belongs to one `Renderer` (one
    /// render, every nested renderer starting empty) and so to one `preview` setting: a mask
    /// drawn for a preview, which may leave out tiny images, never reaches a final render.
    pub(crate) soft_mask_cache: HashMap<u128, Mask>,
    /// PdfCraft patch (30): coloured tiling cells drawn during this render (see [`TilingCells`]).
    /// Like `soft_mask_cache` it belongs to one renderer, so to one `preview` setting.
    tiling_cells: TilingCells,
    pub(crate) outline_cache: Rc<std::cell::RefCell<HashMap<u128, Rc<BezPath>>>>,
    pub(crate) cur_mask: Option<Mask>,
    pub(crate) in_type3_glyph: bool,
    /// Craft patch (viewport cull): this renders a soft mask, which keeps the context area of the
    /// content that set it (see `culls_outside_view`).
    in_soft_mask: bool,
    pub(crate) scaler: Scaler,
    /// PdfCraft patch: low-detail preview render (see `InterpreterSettings::preview`).
    pub(crate) preview: bool,
    // TODO: Remove this once vello_cpu bug with non-transparent images is fixed
    image_transparency_stack: Vec<bool>,
    /// PdfCraft patch (27): set while this renderer draws one ink pass of a group blending
    /// in `DeviceCMYK` (see [`Renderer::draw_isolated_cmyk_group`]).
    ink: InkState,
    /// PdfCraft patch (32): this renderer, drawing a tiling cell, painted something outside every
    /// transparency group with a blend mode other than Normal, so the cell has to be drawn over
    /// its backdrop (see [`Renderer::draw_tiles_on_backdrop`]).
    cell_blends: bool,
    /// PdfCraft patch (32): the tiling pattern `paint_setup` just set up is one whose cell blends
    /// (`cell_blends`); the fill or stroke that asked for it draws its tiles on the backdrop.
    backdrop_tiles: bool,
    /// Craft patch (hard edges): how vector edges are drawn (see [`Edges`]).
    edges: Edges,
    /// Craft patch (skipped images): the page's warning sink, shared with every renderer nested in
    /// this one (see [`Renderer::skip_image`]).
    warning_sink: WarningSinkFn,
}

/// Craft patch (hard edges): how this renderer draws the edges of fills, strokes, glyph outlines
/// and clips. Anti-aliased edges are composited one shape at a time, so two shapes that meet
/// partway across a pixel each cover part of it and the backdrop shows through the join (a grey
/// seam between two black boxes). With hard edges two shapes sharing an edge leave no seam,
/// though a junction of three or more can leave a pixel uncovered; a caller that renders at
/// `k`× and box-averages the result gets smooth edges with no seam along shared edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Edges {
    /// vello_cpu's aliasing threshold: a pixel whose coverage reaches it is covered, any other
    /// is not. `None` anti-aliases.
    threshold: Option<u8>,
    /// Device pixels per output pixel, so the thinnest-stroke floor stays one output pixel when
    /// the caller reduces the render.
    output_pixel: f32,
}

impl Edges {
    /// As without the patch.
    pub(crate) const ANTIALIASED: Self = Self {
        threshold: None,
        output_pixel: 1.0,
    };

    /// Coverage of about half a pixel or more covers it. vello_cpu rounds `255 × area` to the
    /// nearest integer, so where two shapes share an edge and together cover a pixel, their two
    /// coverages sum to at least 255 and one is at least 128. The cutoff is one below that, so
    /// float error in the two areas at an exact half (both a hair under 127.5) still leaves one
    /// side drawing the pixel; both falling below 127 would need an error near 1% of a pixel.
    /// A shape grows by at most about half a pixel. Three or more shapes meeting inside a pixel
    /// can each cover less than half of it and leave it uncovered; vello_cpu's coverage is an
    /// area, so no threshold tiles every junction.
    const HARD_THRESHOLD: u8 = 127;

    /// The edges `hard` asks for, with `output_pixel` device pixels per output pixel (a value
    /// that is not finite or below one counts as one).
    pub(crate) fn new(hard: bool, output_pixel: f32) -> Self {
        Self {
            threshold: hard.then_some(Self::HARD_THRESHOLD),
            output_pixel: if output_pixel.is_finite() && output_pixel > 1.0 {
                output_pixel
            } else {
                1.0
            },
        }
    }

    /// The edges of a soft mask drawn for this renderer: anti-aliased, with the same
    /// thinnest-stroke floor, so a stroke inside the mask is as wide as on the page.
    pub(crate) fn soft_mask(self) -> Self {
        Self {
            threshold: None,
            output_pixel: self.output_pixel,
        }
    }
}

/// PdfCraft patch (30): the cell pixmaps of coloured tiling patterns, keyed by the setting of the
/// pattern (`TilingPattern::instance`) and the cell's size and scale. A page that fills many
/// shapes with one pattern (pdf.js issue 8078 paints 73,047 stencil masks with a pattern whose
/// cell is 3.5 MB) drew and kept a cell per fill, which ran out of memory; the fills now share
/// one. A handful of entries covers a run of fills with one pattern, and bounds what the cache
/// keeps besides what the scene holds anyway.
#[derive(Default)]
/// Each cell is kept with whether it blends (patch (32): `Renderer::cell_blends`), which a cell
/// taken from here has no renderer left to tell.
struct TilingCells(Vec<(TilingCellKey, Arc<Pixmap>, bool)>);

#[derive(Clone, Copy, PartialEq, Eq)]
struct TilingCellKey {
    instance: u64,
    /// Whether this is the bordered cell of a pattern whose step shows one cell (patch (20)).
    one_cell: bool,
    is_stroke: bool,
    pixels: (u16, u16),
    scale: (u64, u64),
    /// PdfCraft patch (79): the pattern's paint-time opacity (`TilingPattern::opacity`,
    /// `hayro-interpret` patch (107)), which the cell is drawn with, so a cached cell is never
    /// reused at another `ca`/`CA`.
    opacity: u64,
}

impl TilingCells {
    const MAX_ENTRIES: usize = 8;

    fn get(&self, key: &TilingCellKey) -> Option<(Arc<Pixmap>, bool)> {
        self.0.iter().find(|(k, _, _)| k == key).map(|(_, cell, blends)| (cell.clone(), *blends))
    }

    fn insert(&mut self, key: TilingCellKey, cell: Arc<Pixmap>, blends: bool) {
        if self.0.len() >= Self::MAX_ENTRIES {
            self.0.remove(0);
        }
        self.0.push((key, cell, blends));
    }
}

/// PdfCraft patch (27): which inks a pass of a `DeviceCMYK` group draws, and whether the
/// group asked for something a pass can't draw.
///
/// A pass paints the complement of ink tints as colour — no ink is white — so the RGB blend
/// functions compute ISO 32000-2 §11.3.4's subtractive blend, `1 − B(1 − cb, 1 − cs)`, and
/// complementing the pixels back gives the tints. The cyan, magenta and yellow pass paints
/// them as red, green and blue, which is also how §11.3.5.3 has the nonseparable modes treat
/// them. The black pass paints black ink as a grey, so a separable mode blends it like any
/// tint, and of the nonseparable modes Hue, Saturation and Color keep the backdrop's grey
/// while Luminosity takes the source's: §11.3.5.3's rule for the K component.
#[derive(Clone, Copy, Default)]
struct InkState {
    pass: Option<InkPass>,
    /// Something in the group has no ink tints (a pattern, an image, an ICCBased CMYK colour):
    /// the group is drawn as before instead.
    unsupported: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InkPass {
    /// Cyan, magenta and yellow as red, green and blue.
    Cmy,
    /// Black as grey.
    K,
}

impl InkState {
    /// The colour a pass paints for `color`; transparent, with the group marked unsupported,
    /// when the colour has no ink tints.
    fn paint(&mut self, pass: InkPass, color: &Color) -> AlphaColor<Srgb> {
        let Some(([c, m, y, k], alpha)) = color.ink_tints() else {
            self.unsupported = true;
            return AlphaColor::TRANSPARENT;
        };
        match pass {
            InkPass::Cmy => AlphaColor::new([1.0 - c, 1.0 - m, 1.0 - y, alpha]),
            InkPass::K => AlphaColor::new([1.0 - k, 1.0 - k, 1.0 - k, alpha]),
        }
    }
}

/// Craft patch (skipped images): an image within the renderer's limits, with every buffer it needs
/// allocated, ready to be drawn (see [`Renderer::prepare_image`]). A copy shares the pixels.
#[derive(Clone)]
struct PreparedImage {
    pixels: Arc<Pixmap>,
    quality: ImageQuality,
    /// From the pixels to the device.
    transform: Affine,
    /// The image's alpha when it is drawn as a layer over the image, not in its pixels.
    mask: Option<Mask>,
    /// Whether the image or its mask keeps its resolution because it could not be resampled within
    /// the limits. The draw logs it.
    kept: bool,
}

/// Craft patch (skipped images): an image and the bits of its transform's coefficients.
type ImagePlacement = (u128, [u64; 6]);

fn image_placement(image: &hayro_interpret::RasterImage<'_>, transform: Affine) -> ImagePlacement {
    (image.cache_key(), transform.as_coeffs().map(f64::to_bits))
}

/// Craft patch (skipped images): what an erase pass did for one drawing of an unmasked image.
#[derive(Clone)]
enum ErasedImage {
    /// The image could not be prepared, so nothing was cleared for it.
    LeftOut,
    /// What is under the image was cleared. The pixels are kept for the draw while
    /// [`MAX_KEPT_IMAGE_BYTES`] allows it; without them the draw prepares the image again.
    Cleared(Option<PreparedImage>),
}

/// Craft patch (skipped images): the most memory that the pixels and alpha masks kept from erase
/// passes and from the first blend-mode pass take.
const MAX_KEPT_IMAGE_BYTES: usize = 64 << 20;

#[cfg(test)]
thread_local! {
    /// Replaces `MAX_KEPT_IMAGE_BYTES` on this thread.
    pub(crate) static KEPT_IMAGE_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_KEPT_IMAGE_BYTES) };
}

#[cfg(test)]
fn max_kept_image_bytes() -> usize {
    KEPT_IMAGE_BYTES.get()
}

#[cfg(not(test))]
fn max_kept_image_bytes() -> usize {
    MAX_KEPT_IMAGE_BYTES
}

/// Craft patch (skipped images): the unmasked images the erase pass of a group met. The group is
/// drawn after its erase pass and meets the same images in the same order. Each is drawn only if
/// the pass cleared what is under it, or it would be drawn over the artwork it should have
/// replaced. One image can be drawn several times in one place, under different clips.
struct ErasedImages {
    /// The length of `Renderer::knockout` while the group is drawn.
    depth: usize,
    /// The drawings of each image in one place, with their numbers in the pass, in order.
    drawings: HashMap<ImagePlacement, Vec<(usize, ErasedImage)>>,
    /// How many drawings the pass met.
    count: usize,
    /// The number of the first drawing that the draw has not come to.
    next: usize,
    /// `count` and `nested_count` at the end of each form and Type 3 glyph in which the pass met an
    /// image, form or Type 3 glyph, by its number in the pass. The others are not kept: content can
    /// name any number of forms that the page's budget refuses.
    nested_ends: HashMap<usize, (usize, usize)>,
    /// How many forms and Type 3 glyphs the pass came to.
    nested_count: usize,
    /// The number of the first form or Type 3 glyph that the draw has not come to.
    next_nested: usize,
    /// The numbers of the forms and Type 3 glyphs that are being drawn, innermost last, and `count`
    /// at their start.
    open_nested: Vec<(usize, usize)>,
    /// `next` and `next_nested` at the start of a nested knockout group drawn in blend-mode passes,
    /// by the length of `Renderer::knockout` in it. Every pass meets the images of the group again.
    pass_starts: HashMap<usize, (usize, usize)>,
    /// The size of the pixels kept for this group.
    kept_bytes: usize,
}

impl ErasedImages {
    fn new(depth: usize) -> Self {
        Self {
            depth,
            drawings: HashMap::new(),
            count: 0,
            next: 0,
            nested_ends: HashMap::new(),
            nested_count: 0,
            next_nested: 0,
            open_nested: Vec::new(),
            pass_starts: HashMap::new(),
            kept_bytes: 0,
        }
    }

    /// A form or a Type 3 glyph begins, in the pass (`recording`) or in the draw.
    fn begin_nested(&mut self, recording: bool) {
        let next = if recording { &mut self.nested_count } else { &mut self.next_nested };
        self.open_nested.push((*next, self.count));
        *next += 1;
    }

    /// The innermost form or Type 3 glyph ended. The draw goes on behind the images the pass met in
    /// it: the page's budget for nested content can run out between the two, and the draw then
    /// doesn't come to them.
    fn end_nested(&mut self, recording: bool) {
        let Some((number, count)) = self.open_nested.pop() else {
            return;
        };
        if recording {
            if (count, number + 1) != (self.count, self.nested_count) {
                self.nested_ends.insert(number, (self.count, self.nested_count));
            }
        } else if let Some(end) = self.nested_ends.get(&number) {
            (self.next, self.next_nested) = *end;
        }
    }

    fn record(&mut self, placement: ImagePlacement, image: ErasedImage) {
        self.drawings.entry(placement).or_default().push((self.count, image));
        self.count += 1;
    }

    /// What the pass did for the drawing of `placement` that the draw comes to now; `None` when the
    /// pass did not meet it.
    fn come_to(&mut self, placement: &ImagePlacement) -> Option<ErasedImage> {
        let drawings = self.drawings.get(placement)?;
        let (number, image) = drawings.get(drawings.partition_point(|(number, _)| *number < self.next))?;
        self.next = number + 1;
        Some(image.clone())
    }

    /// The pass of blend mode `mode` over a nested knockout group starts. The Normal pass is the
    /// first one.
    fn start_pass(&mut self, depth: usize, mode: BlendMode) {
        if mode == BlendMode::Normal {
            self.pass_starts.insert(depth, (self.next, self.next_nested));
        } else if let Some(start) = self.pass_starts.get(&depth) {
            (self.next, self.next_nested) = *start;
        }
    }
}

/// Craft patch (skipped images): the images that the Normal pass over a knockout group met. Each
/// later pass meets the same images in the same order and uses the same outcomes, so an image is
/// cleared for and drawn in every pass or in none.
struct PassImages {
    /// `depth` is the length of `Renderer::knockout` in the group.
    images: ErasedImages,
    /// How many passes have not ended; `None` during the Normal pass, which finds the others.
    left: Option<usize>,
}

#[derive(Clone, Copy)]
enum ImagePixelFormat {
    Luma,
    Rgb,
    Rgba,
}

impl Renderer {
    /// PdfCraft patch (22): whether the innermost transparency group is a knockout group.
    fn in_knockout(&self) -> bool {
        self.knockout.last().copied().unwrap_or(false)
    }

    /// PdfCraft patch (26): the blend-mode pass of the innermost group, when that group is a
    /// knockout group drawn in passes, so the element now drawn is one of its own elements.
    fn knockout_pass(&mut self) -> Option<&mut KnockoutPass> {
        let depth = self.knockout.len();
        if !self.in_knockout() {
            return None;
        }
        self.knockout_passes.last_mut().filter(|pass| pass.depth == depth)
    }

    /// PdfCraft patch (26): whether an element of blend mode `mode` belongs to another pass than
    /// the current one, so here it clears what is under its shape instead of painting. Records
    /// the mode for its own pass.
    fn knockout_pass_skips(&mut self, mode: BlendMode) -> bool {
        let Some(pass) = self.knockout_pass() else {
            return false;
        };
        if mode == pass.mode {
            return false;
        }
        if !pass.other_modes.contains(&mode) {
            pass.other_modes.push(mode);
        }
        true
    }

    pub(crate) fn new(
        width: u16,
        height: u16,
        settings: RenderSettings,
        cache: &RenderCache<'_>,
        color_replacement: Option<ColorReplacement>,
        preview: bool,
        edges: Edges,
        warning_sink: WarningSinkFn,
    ) -> Self {
        // PdfCraft patch (34): with the coverage budget.
        let mut ctx = budgeted_context(width, height, settings);
        ctx.set_aliasing_threshold(edges.threshold);
        Self {
            ctx,
            color_replacement,
            in_annotations: false,
            knockout: Vec::new(),
            erasing: false,
            knockout_passes: Vec::new(),
            erase_groups: 0,
            prepared_image: None,
            erased_images: Vec::new(),
            pass_images: None,
            logged_kept_images: HashSet::new(),
            inside_pattern: false,
            soft_mask_cache: HashMap::default(),
            tiling_cells: TilingCells::default(),
            outline_cache: cache.outline_cache.clone(),
            cur_mask: None,
            in_type3_glyph: false,
            in_soft_mask: false,
            scaler: Scaler::new(ResamplingFunction::CatmullRom),
            preview,
            image_transparency_stack: Vec::new(),
            ink: InkState::default(),
            cell_blends: false,
            backdrop_tiles: false,
            edges,
            warning_sink,
        }
    }

    /// PdfCraft patch: returns the stroke's reach for [`may_paint_canvas`].
    fn set_stroke_properties(
        &mut self,
        stroke_props: &StrokeProps,
        is_text: bool,
        path: &BezPath,
    ) -> f64 {
        // Craft patch (hard edges): the floor is in output pixels, so a render the caller reduces
        // keeps its hairlines one output pixel wide.
        let threshold = (if is_text { 0.25 } else { 1.0 }) * self.edges.output_pixel;

        // Best-effort attempt to ensure a line width of at least 1.0, as required by the PDF
        // specification. If we are stroking text, we reduce the threshold as it will otherwise
        // lead to very bold-looking text at low resolutions.
        let min_factor = max_factor(self.ctx.transform());
        // PdfCraft patch (35): the minimum is applied in device space alone. Upstream first
        // floored the width at 0.01 in user space, so under a large matrix a zero or tiny width
        // came out far wider than a pixel (0.0012 under a 543× form matrix drew about 6 pt wide).
        // ISO 32000-2 §8.4.3.2 gives the width in user space and makes 0 the thinnest line the
        // device can draw. A NaN or negative width counts as 0. Where no device minimum applies
        // (inside a pattern or a Type 3 glyph, or under a matrix that collapses or isn't finite),
        // the 0.01 floor stays, so no stroke is drawn 0 or NaN wide. The minimum is taken along
        // the direction the matrix shrinks most (`smallest_stretch`), so a thin stroke is at least
        // the threshold across whichever way it runs: under `400 0 0 100 cm`, one along the larger
        // scale only would have left a vertical zero-width line a quarter of a pixel wide.
        let thinnest = (f64::from(threshold) / smallest_stretch(self.ctx.transform())) as f32;
        // Only enforce line width if not inside of pattern or type 3 glyph.
        let device_minimum = !self.inside_pattern
            && !self.in_type3_glyph
            && thinnest.is_finite()
            && thinnest > 0.0;
        let mut line_width = stroke_props.line_width.max(0.0);
        if !device_minimum {
            line_width = line_width.max(0.01);
        } else if line_width < thinnest {
            line_width = thinnest;
        }

        // PdfCraft patch: a stroke far wider than the canvas looks the same as one a few canvases
        // wide, but its geometry grows with the width: a fuzzed `/LW 9223372036854775807`
        // allocated 10 GB in stroke expansion.
        let widest = 4.0 * (f32::from(self.ctx.width()) + f32::from(self.ctx.height()));
        if min_factor.is_finite() && min_factor > 0.0 && line_width * min_factor > widest {
            line_width = widest / min_factor;
        }
        // PdfCraft patch (35): the cap is taken along the largest stretch, so under a matrix far
        // more stretched one way than the other it could leave a line thinner than a pixel
        // across the other way; the device minimum still applies there, as long as the width it
        // gives reaches at most `MAX_MINIMUM_REACH` device pixels along the largest stretch, so
        // a matrix that all but collapses one axis can't bring back the geometry the cap bounds.
        if device_minimum
            && line_width < thinnest
            && min_factor.is_finite()
            && thinnest * min_factor <= MAX_MINIMUM_REACH
        {
            line_width = thinnest;
        }

        let stroke = kurbo::Stroke {
            width: line_width as f64,
            join: stroke_props.line_join,
            miter_limit: stroke_props.miter_limit as f64,
            start_cap: stroke_props.line_cap,
            end_cap: stroke_props.line_cap,
            // PdfCraft patch: see `usable_dash_pattern`.
            dash_pattern: usable_dash_pattern(
                path,
                &stroke_props.dash_array,
                self.ctx.transform(),
            )
            .into(),
            dash_offset: if stroke_props.dash_offset.is_finite() {
                stroke_props.dash_offset as f64
            } else {
                0.0
            },
        };

        let reach = stroke_reach(&stroke);
        self.ctx.set_stroke(stroke);
        reach
    }

    /// Craft patch (skipped images): logs `reason` and reports an image that is left out because it
    /// is past one of this renderer's limits or its buffer can't be allocated, with the warning the
    /// interpreter gives for an image past its decode limits.
    fn skip_image(&self, reason: &str) {
        log::warn!("{reason}; image skipped");
        (self.warning_sink)(InterpreterWarning::ImageDecodeFailure);
    }

    /// Craft patch (skipped images): the RGB samples of `stencil` drawn in one `color`, or `None`,
    /// reported, when they are past the limits or can't be allocated. They are not allocated for a
    /// stencil `draw_image` would skip when drawn with `transform`; `in_type3_glyph` tells whether
    /// it is drawn as a Type 3 glyph's image (see [`raster_plan`]).
    fn stencil_ink(&self, stencil: &LumaData, color: [u8; 3], transform: &Affine, in_type3_glyph: bool) -> Option<Vec<u8>> {
        let Some(len) = source_byte_len(stencil.width, stencil.height, 3, MAX_IMAGE_PIXELS) else {
            self.skip_image("Stencil mask dimensions exceeded the buffer limit");
            return None;
        };
        let scales = image_scales(transform)?;
        if raster_plan(&RasterSource::rgb_under(stencil, in_type3_glyph), transform, scales).is_none() {
            self.skip_image("Stencil mask does not fit the backend at the size it is drawn");
            return None;
        }
        let Some(mut ink) = image_buffer(len) else {
            self.skip_image("Stencil mask buffer could not be allocated");
            return None;
        };
        ink.resize(len, color[0]);
        if color != [color[0]; 3] {
            ink.as_chunks_mut::<3>().0.fill(color);
        }
        Some(ink)
    }

    /// `image_data` drawn with `image_transform` under a mask layer made from `alpha_data`, or
    /// `None` with a warning if either exceeds a renderer limit or if a sample buffer for
    /// either can't be allocated.
    fn prepare_image_with_alpha_mask(
        &self,
        image_data: ImageData,
        mut alpha_data: LumaData,
        image_transform: Affine,
    ) -> Option<PreparedImage> {
        // PdfCraft patch: mismatched masks need a dummy RGB staging image. Validate and
        // reserve it before creating/pushing any mask, so failure skips the whole image.
        let Some(len) = source_byte_len(alpha_data.width, alpha_data.height, 3, MAX_IMAGE_PIXELS)
        else {
            self.skip_image("Image alpha-mask staging dimensions exceeded the buffer limit");
            return None;
        };
        let transform = image_transform
            * Affine::scale_non_uniform(
                image_data.width() as f64 / alpha_data.width as f64,
                image_data.height() as f64 / alpha_data.height as f64,
            );
        // PdfCraft patch (#1649): a mask that differs in size from its image carries the
        // shape on its own (Word saves text as a tiny black image with a glyph-bitmap mask).
        // Shrunk by nearest-neighbour it keeps one sample in N and drops every stroke thinner
        // than N mask pixels, so a shrunk mask is filtered whatever its `/Interpolate`, which
        // only asks for smoothing when the mask is enlarged.
        let (x, y) = x_y_advances(&transform);
        if x.length() < 1.0 || y.length() < 1.0 {
            alpha_data.interpolate = true;
        }
        // Craft patch (skipped images): a mask the renderer below would skip hides the whole image,
        // so its staging image isn't allocated.
        let scales = image_scales(&transform)?;
        if raster_plan(&RasterSource::rgb_under(&alpha_data, false), &transform, scales).is_none() {
            self.skip_image("Image alpha mask does not fit the backend at the size it is drawn");
            return None;
        }
        let Some(mut dummy_rgb) = image_buffer(len) else {
            self.skip_image("Image alpha-mask staging buffer could not be allocated");
            return None;
        };
        dummy_rgb.resize(len, 0);
        let (mask, mask_kept) = {
            let mut renderer = Self {
                ctx: budgeted_context(
                    self.ctx.width(),
                    self.ctx.height(),
                    derive_settings(self.ctx.render_settings()),
                ),
                // PdfCraft patch: this renders an image's alpha mask, which must keep its
                // original values, so it is never remapped by the reading-colours setting.
                color_replacement: None,
                in_annotations: false,
                knockout: Vec::new(),
                erasing: false,
                knockout_passes: Vec::new(),
                erase_groups: 0,
                prepared_image: None,
                erased_images: Vec::new(),
                pass_images: None,
                logged_kept_images: HashSet::new(),
                inside_pattern: false,
                soft_mask_cache: HashMap::default(),
                tiling_cells: TilingCells::default(),
                outline_cache: self.outline_cache.clone(),
                cur_mask: None,
                in_type3_glyph: false,
                in_soft_mask: false,
                scaler: self.scaler,
                preview: self.preview,
                image_transparency_stack: Vec::new(),
                ink: InkState::default(),
                cell_blends: false,
                backdrop_tiles: false,
                // Craft patch (hard edges): an image's alpha mask is drawn as an image, which keeps
                // anti-aliased edges (and draws no strokes).
                edges: Edges::ANTIALIASED,
                warning_sink: self.warning_sink.clone(),
            };
            let mut mask_pix = offscreen_pixmap(self.ctx.width(), self.ctx.height(), false);
            let rgb_data = ImageData::Rgb(RgbData {
                data: dummy_rgb,
                width: alpha_data.width,
                height: alpha_data.height,
                interpolate: alpha_data.interpolate,
                one_bit: alpha_data.one_bit,
                scale_factors: alpha_data.scale_factors,
            });
            // Note that there is a circle between `prepare_image` and
            // `prepare_image_with_alpha_mask`, but the latter is only called if the dimensions or
            // interpolate values between alpha_data and rgb_data don't match, which they do here.
            let mut staged = renderer.prepare_image(rgb_data, Some(alpha_data), transform)?;
            // Logged when the image is drawn under its mask.
            let kept = std::mem::take(&mut staged.kept);
            renderer.draw_prepared_image(staged);
            renderer.ctx.flush();
            let mut resources = vello_cpu::Resources::default();
            renderer.ctx.render_to_pixmap(&mut resources, &mut mask_pix);
            (Mask::new_alpha(&mask_pix), kept)
        };

        let image = self.prepare_image(image_data, None, image_transform)?;
        Some(PreparedImage { mask: Some(mask), kept: image.kept || mask_kept, ..image })
    }

    fn resize_image_data(
        &self,
        data: Vec<u8>,
        src_width: u32,
        src_height: u32,
        new_width: u32,
        new_height: u32,
        pixel_format: ImagePixelFormat,
        interpolate: bool,
    ) -> (Vec<u8>, u32, u32) {
        // PdfCraft patch (#624): `/Interpolate` governs the pre-minification pass too. Using
        // Catmull-Rom here for an image that did not request interpolation blends hard edges
        // before ImageQuality::Low gets a chance to sample it. Keep the pre-resize (and its
        // bounded memory/performance behaviour), but use nearest-neighbour when interpolation
        // is disabled. PDF's default for `/Interpolate` is false.
        let nearest = Scaler::new(ResamplingFunction::Nearest);
        let scaler = if interpolate { &self.scaler } else { &nearest };
        let resized = match pixel_format {
            ImagePixelFormat::Luma => self.resize_image_data_impl::<1>(
                scaler,
                interpolate,
                data,
                src_width,
                src_height,
                new_width,
                new_height,
                |scaler, source_size, target_size| {
                    scaler.plan_planar_resampling(source_size, target_size)
                },
            ),
            ImagePixelFormat::Rgb => self.resize_image_data_impl::<3>(
                scaler,
                interpolate,
                data,
                src_width,
                src_height,
                new_width,
                new_height,
                |scaler, source_size, target_size| {
                    scaler.plan_rgb_resampling(source_size, target_size)
                },
            ),
            ImagePixelFormat::Rgba => self.resize_image_data_impl::<4>(
                scaler,
                interpolate,
                data,
                src_width,
                src_height,
                new_width,
                new_height,
                |scaler, source_size, target_size| {
                    scaler.plan_rgba_resampling(source_size, target_size, true)
                },
            ),
        };
        match resized {
            Ok(out) => (out, new_width, new_height),
            Err(original) => {
                log::warn!(
                    "Image resampling failed or exceeded its buffer limit; falling back to source data"
                );
                (original, src_width, src_height)
            }
        }
    }

    fn resize_image_data_impl<const N: usize>(
        &self,
        scaler: &Scaler,
        interpolate: bool,
        data: Vec<u8>,
        src_width: u32,
        src_height: u32,
        new_width: u32,
        new_height: u32,
        plan: impl FnOnce(
            &Scaler,
            ImageSize,
            ImageSize,
        ) -> Result<Arc<Resampling<u8, N>>, PicScaleError>,
    ) -> Result<Vec<u8>, Vec<u8>> {
        // PdfCraft patch: validate before constructing a plan or allocating its output/scratch.
        // Returning the owned input preserves both its pixels and dimensions on any failure.
        let resized = (|| {
            let len = resampling_byte_len(
                (src_width, src_height),
                (new_width, new_height),
                N,
                data.len(),
                MAX_IMAGE_PIXELS,
                interpolate,
            )?;
            let source_size = ImageSize::new(src_width as usize, src_height as usize);
            let target_size = ImageSize::new(new_width as usize, new_height as usize);
            let src = ImageStore::<u8, N>::from_slice(&data, source_size.width, source_size.height)
                .ok()?;
            let plan = plan(scaler, source_size, target_size).ok()?;
            let scratch_len = plan.scratch_size();
            // Nearest-neighbour needs no scratch, so any scratch it reports is refused.
            let scratch_bound = if interpolate {
                resampling_scratch_byte_len(
                    (src_width, src_height),
                    (new_width, new_height),
                    N,
                    MAX_IMAGE_PIXELS,
                )?
            } else {
                0
            };
            if scratch_len > scratch_bound {
                return None;
            }
            let mut out = image_buffer(len)?;
            out.resize(len, 0);
            let mut dst =
                ImageStoreMut::<u8, N>::from_slice(&mut out, target_size.width, target_size.height)
                    .ok()?;
            let mut scratch = image_buffer(scratch_len)?;
            scratch.resize(scratch_len, 0);
            plan.resample_with_scratch(&src, &mut dst, &mut scratch)
                .ok()?;
            Some(out)
        })();
        match resized {
            Some(out) => Ok(out),
            None => Err(data),
        }
    }

    /// The size an image of `width` x `height` samples is decoded at to be drawn with
    /// `transform`, or `None` if `draw_image` skips it: off the canvas (PdfCraft patch: see
    /// `may_paint_rect`; checked before decoding, so a tile no longer decodes every image on its
    /// page), collapsed to no area, or, in a preview, covering only a few device pixels (PdfCraft patch; final renders
    /// always draw them). Both sides are the lengths of the image's axes on the device, from the
    /// transform's linear part (PdfCraft patch, #3884: mapping the corners as points took in the
    /// translation, so on a `/Rotate 90` page a corner on the device origin gave a side of 0,
    /// which `hayro-jpeg2000` divides the image size by); as the decode hint each is at least 1.
    fn image_draw_size(&self, width: u32, height: u32, transform: Affine) -> Option<(u32, u32)> {
        if !may_paint_rect(
            Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
            transform,
            self.ctx.width(),
            self.ctx.height(),
        ) {
            return None;
        }
        // Craft patch (skipped images): an image collapsed to a line or a point covers no area, so
        // none of it is missing when it isn't drawn.
        if is_flat(&transform) {
            return None;
        }
        let (x_axis, y_axis) = x_y_advances(&transform);
        // `as` saturates, and turns NaN into 0.
        let drawn_width = (f64::from(width) * x_axis.length()).ceil() as u32;
        let drawn_height = (f64::from(height) * y_axis.length()).ceil() as u32;
        if self.preview && drawn_width.saturating_mul(drawn_height) < PREVIEW_MIN_IMAGE_AREA {
            return None;
        }
        Some((drawn_width.max(1), drawn_height.max(1)))
    }

    fn draw_image(&mut self, image_data: ImageData, alpha_data: Option<LumaData>) {
        if let Some(image) = self.prepare_image(image_data, alpha_data, *self.ctx.transform()) {
            self.draw_prepared_image(image);
        }
    }

    /// Craft patch (skipped images): the pixels `image` is drawn with, decoded at `size` and placed
    /// by `transform`, or `None` when it doesn't decode or is left out (see `prepare_image`).
    fn prepare_raster(
        &self,
        image: &hayro_interpret::RasterImage<'_>,
        transform: Affine,
        size: (u32, u32),
    ) -> Option<PreparedImage> {
        let mut prepared = None;
        image.with_rgba(
            |image, alpha| {
                let (sx, sy) = image.scale_factors();
                let transform = transform * Affine::scale_non_uniform(sx as f64, sy as f64);
                prepared = self.prepare_image(image, alpha, transform);
            },
            Some(size),
        );
        prepared
    }

    /// Craft patch (skipped images): `prepare_raster` for an image that is drawn now, or `None` when
    /// the erase pass of the group around it (see [`ErasedImages`]) or an earlier blend-mode pass
    /// (see [`PassImages`]) left it out. Pixels kept from that pass are used again.
    fn prepare_drawn_raster(
        &mut self,
        image: &hayro_interpret::RasterImage<'_>,
        transform: Affine,
        size: (u32, u32),
    ) -> Option<PreparedImage> {
        // The last entry is the pass that is running. The one before it, of the innermost group
        // being drawn, already follows the groups around that group.
        let finished = self.erased_images.len().saturating_sub(usize::from(self.erasing));
        let erased = self.erased_images[..finished].last_mut().filter(|erased| erased.count > 0);
        if erased.is_none() && self.pass_images.is_none() {
            // The placement of an inline image hashes all of its data.
            return self.prepare_raster(image, transform, size);
        }
        let placement = image_placement(image, transform);
        let earlier = erased
            .and_then(|erased| erased.come_to(&placement))
            .or_else(|| {
                let passes = self.pass_images.as_mut().filter(|passes| passes.left.is_some())?;
                passes.images.come_to(&placement)
            });
        match earlier {
            Some(ErasedImage::LeftOut) => None,
            Some(ErasedImage::Cleared(Some(kept))) => Some(kept),
            Some(ErasedImage::Cleared(None)) => self.prepare_raster(image, transform, size),
            None => {
                let mut prepared = self.prepare_raster(image, transform, size);
                if self.pass_images.as_ref().is_some_and(|passes| passes.left.is_none()) {
                    let (outcome, bytes) = self.image_outcome(prepared.as_mut());
                    if let Some(passes) = &mut self.pass_images {
                        passes.images.kept_bytes += bytes;
                        passes.images.record(placement, outcome);
                    }
                }
                prepared
            }
        }
    }

    /// Craft patch (skipped images): notes for the draw what the running erase pass did for an
    /// image: `prepared`, or nothing when it was left out.
    fn record_erased_image(&mut self, placement: ImagePlacement, prepared: Option<&mut PreparedImage>) {
        let (outcome, bytes) = self.image_outcome(prepared);
        if let Some(erased) = self.erased_images.last_mut() {
            erased.kept_bytes += bytes;
            erased.record(placement, outcome);
        }
    }

    /// Craft patch (skipped images): the outcome to note for an image that was `prepared`, or left
    /// out, and the bytes of the pixels and the alpha mask it keeps.
    fn image_outcome(&self, prepared: Option<&mut PreparedImage>) -> (ErasedImage, usize) {
        let Some(prepared) = prepared else {
            return (ErasedImage::LeftOut, 0);
        };
        // One byte for each pixel of the canvas.
        let mask = prepared.mask.as_ref().map_or(0, |mask| usize::from(mask.width()) * usize::from(mask.height()));
        // Pixels that a group further out keeps are shared, and counted there with their mask.
        let bytes = match Arc::get_mut(&mut prepared.pixels) {
            Some(pixels) => {
                // The draw may need this mark, and could not set it on shared pixels.
                pixels.set_may_have_transparency(true);
                size_of_val(pixels.data()).saturating_add(mask)
            }
            None => 0,
        };
        let passes = self.pass_images.iter().map(|passes| &passes.images);
        let kept_bytes: usize = self.erased_images.iter().chain(passes).map(|images| images.kept_bytes).sum();
        if bytes <= max_kept_image_bytes().saturating_sub(kept_bytes) {
            (ErasedImage::Cleared(Some(prepared.clone())), bytes)
        } else {
            (ErasedImage::Cleared(None), 0)
        }
    }

    /// Craft patch (skipped images): calls `f` for the images of each group that a form or a Type 3
    /// glyph drawn now belongs to, and whether they are being recorded. These are the entries that
    /// `prepare_drawn_raster` and `record_erased_image` use.
    fn for_nested_images(&mut self, f: impl Fn(&mut ErasedImages, bool)) {
        let finished = self.erased_images.len().saturating_sub(usize::from(self.erasing));
        let (drawn, running) = self.erased_images.split_at_mut(finished);
        if let Some(erased) = drawn.last_mut() {
            f(erased, false);
        }
        if let Some(erased) = running.last_mut() {
            f(erased, true);
        }
        if let Some(passes) = &mut self.pass_images {
            f(&mut passes.images, passes.left.is_none());
        }
    }

    /// Craft patch (skipped images): the pass of blend mode `mode` over the innermost group starts.
    fn start_image_pass(&mut self, mode: BlendMode) {
        let depth = self.knockout.len();
        if let Some(erased) = self.erased_images.last_mut() {
            erased.start_pass(depth, mode);
        } else if let Some(passes) = &mut self.pass_images {
            if passes.images.depth == depth {
                passes.images.next = 0;
                passes.images.next_nested = 0;
            }
        } else if mode == BlendMode::Normal {
            self.pass_images = Some(PassImages { images: ErasedImages::new(depth), left: None });
        }
    }

    /// Craft patch (skipped images): a pass over the group at `depth` ended, in which elements had
    /// `other_modes` other blend modes. The Normal pass meets every mode, and each has one pass.
    fn end_image_pass(&mut self, depth: usize, other_modes: usize) {
        if let Some(passes) = self.pass_images.as_mut().filter(|passes| passes.images.depth == depth) {
            let left = passes.left.map_or(other_modes, |left| left.saturating_sub(1));
            passes.left = Some(left);
            if left == 0 {
                self.pass_images = None;
            }
        }
    }

    /// Craft patch (skipped images): draws what `prepare_image` made. The limits and buffers are
    /// checked there; only the canvas's `max_coverage` can still leave the image out.
    fn draw_prepared_image(&mut self, mut image: PreparedImage) {
        let masked = image.mask.is_some();
        if (masked || self.force_images_may_have_transparency()) && !image.pixels.may_have_transparency() {
            // Doesn't copy the pixels: shared ones have the mark (`record_erased_image`).
            Arc::make_mut(&mut image.pixels).set_may_have_transparency(true);
        }
        if image.kept {
            log::warn!("Image resampling exceeded its buffer limit; retaining the original resolution");
        }
        if let Some(mask) = image.mask {
            self.ctx.push_mask_layer(mask);
        }
        self.draw_pixmap(image.pixels, image.quality, image.transform);
        if masked {
            self.ctx.pop_layer();
        }
    }

    /// Craft patch (skipped images): the pixels an image is drawn with, for `cur_transform`, or
    /// `None` when the image is left out. The limits are checked and the image's sample buffers
    /// are allocated here, before anything is drawn or cleared. An image past a limit, or whose
    /// sample buffers can't be allocated, is reported.
    fn prepare_image(
        &self,
        image_data: ImageData,
        alpha_data: Option<LumaData>,
        cur_transform: Affine,
    ) -> Option<PreparedImage> {
        let (x_scale, y_scale) = image_scales(&cur_transform)?;
        let (source_width, source_height) = (image_data.width(), image_data.height());
        let channels = match &image_data {
            ImageData::Luma(_) => 1,
            ImageData::Rgb(_) => 3,
        };
        let data_len = match &image_data {
            ImageData::Luma(a) => a.data.len(),
            ImageData::Rgb(a) => a.data.len(),
        };
        if source_byte_len(source_width, source_height, channels, MAX_IMAGE_PIXELS)
            != Some(data_len)
        {
            self.skip_image("Image has invalid or over-limit source dimensions/data");
            return None;
        }
        let interpolate = image_data.interpolate();
        let requested_resize = x_scale < 1.0 || y_scale < 1.0;
        let raster_source = RasterSource {
            size: (source_width, source_height),
            channels,
            alpha: alpha_data.is_some(),
            interpolate,
            one_bit: image_data.one_bit() || alpha_data.as_ref().is_some_and(|a| a.one_bit),
            in_type3_glyph: self.in_type3_glyph,
        };
        let area = raster_source.shrinks_by_area((x_scale, y_scale));
        let mut alpha_data = alpha_data;
        if let Some(a) = alpha_data.take() {
            if source_byte_len(a.width, a.height, 1, MAX_IMAGE_PIXELS) != Some(a.data.len()) {
                self.skip_image("Image has invalid or over-limit alpha dimensions/data");
                return None;
            }
            if a.width != source_width || a.height != source_height || a.interpolate != interpolate
            {
                // PdfCraft patch: a soft mask no larger than its area-shrunk image is sampled onto
                // the image's grid, so colour and mask are averaged together, premultiplied. Drawn
                // as a mask layer over the image instead, the averaged colour (transparent samples
                // included) was multiplied by the averaged mask, and the colour of transparent
                // samples showed at the mask's edges. A larger mask carries detail the image does
                // not (#1649) and keeps the layer.
                let on_grid = (area && a.width <= source_width && a.height <= source_height)
                    .then(|| mask_on_image_grid(&a, source_width, source_height))
                    .flatten();
                match on_grid {
                    Some(data) => {
                        alpha_data = Some(LumaData {
                            data,
                            width: source_width,
                            height: source_height,
                            interpolate,
                            ..a
                        });
                    }
                    None => {
                        return self.prepare_image_with_alpha_mask(image_data, a, cur_transform);
                    }
                }
            } else {
                alpha_data = Some(a);
            }
        }
        let mut quality = if interpolate {
            ImageQuality::Medium
        } else {
            ImageQuality::Low
        };
        let has_alpha = alpha_data.is_some();
        let mut may_have_transparency = has_alpha;
        let Some(((new_width, new_height), snapped, kept)) =
            raster_plan(&raster_source, &cur_transform, (x_scale, y_scale))
        else {
            self.skip_image("Image does not fit the backend at the size it is drawn");
            return None;
        };
        // PdfCraft patch (#624): High is bicubic and would blend the nearest pre-resize of an image
        // that did not request interpolation, so only interpolated glyph images are promoted.
        if requested_resize && self.in_type3_glyph && interpolate {
            quality = ImageQuality::High;
        }
        // PdfCraft patch (#7936): a minified 1-bit Type 3 glyph (`area` is true, `!interpolate`)
        // is drawn with an unsnapped, often fractional device transform; bilinear (`Medium`)
        // sampling of the area-averaged raster preserves thin-stroke coverage instead of dropping
        // it with nearest-neighbour (`Low`), while non-1-bit Type 3 glyphs (`area == false`) keep
        // `Low`.
        if self.in_type3_glyph && area {
            quality = ImageQuality::Medium;
        }
        // PdfCraft patch: an image the size of a page scan is smoothed when drawn above its
        // resolution, even without `/Interpolate`: bilinearly, as images that ask for it are.
        // Scans rarely ask, and drawn nearest-neighbour each sample of a zoomed scan became a
        // block, so the edges of its text were staircases. Bicubic looked the same on a zoomed
        // 300 dpi scan and drew its tiles five times slower. Smaller images (icons, QR codes,
        // pixel art) keep their hard pixels. A scan shrunk on one side and stretched on the other
        // is smoothed too: the area shrink leaves the shrunk side at 1:1, where bilinear adds
        // nothing, and the stretched side would otherwise be drawn nearest-neighbour.
        if !interpolate
            && !self.in_type3_glyph
            && (x_scale > SMOOTHED_IMAGE_SCALE || y_scale > SMOOTHED_IMAGE_SCALE)
            && source_width.min(source_height) >= SMOOTHED_IMAGE_SIDE
        {
            quality = ImageQuality::Medium;
        }
        let needs_resize = (new_width, new_height) != (source_width, source_height);

        // PdfCraft patch (#624): a minified image with a soft mask that is neither interpolated nor
        // area-averaged (a Type 3 glyph image, or a source wider than MAX_RESAMPLING_SOURCE_SIDE)
        // is nearest-sampled straight into premultiplied target RGBA. That skips the
        // full-resolution RGBA copy below and the premultiply pass after it. PdfCraft patch: an
        // area-averaged one (a stencil's ink, or an image under its mask) skips them too, and is
        // premultiplied a source row at a time as it is averaged (`area_shrink_premultiplied`).
        let direct = match &alpha_data {
            Some(alpha) if needs_resize && !interpolate && !area => nearest_premultiplied_rgba(
                &image_data,
                &alpha.data,
                (source_width, source_height),
                (new_width, new_height),
            ),
            Some(alpha) if needs_resize && area => area_shrink_premultiplied(
                &image_data,
                &alpha.data,
                (source_width, source_height),
                (new_width, new_height),
            ),
            _ => None,
        };
        let mut premultiplied = direct.is_some();
        // Preserve the single-channel/RGB fast paths. With alpha, expand directly to RGBA;
        // every source and alpha length was validated before zipping or allocating.
        let (data, format) = match (direct, image_data, alpha_data) {
            (Some(rgba), _, _) => (rgba, ImagePixelFormat::Rgba),
            (None, ImageData::Luma(luma), None) => (luma.data, ImagePixelFormat::Luma),
            (None, ImageData::Rgb(rgb), None) => (rgb.data, ImagePixelFormat::Rgb),
            (None, image, Some(alpha)) => {
                let Some(len) = source_byte_len(source_width, source_height, 4, MAX_IMAGE_PIXELS)
                else {
                    self.skip_image("Image RGBA dimensions exceeded the buffer limit");
                    return None;
                };
                let Some(mut rgba) = image_buffer(len) else {
                    self.skip_image("Image RGBA buffer could not be allocated");
                    return None;
                };
                match image {
                    ImageData::Luma(luma) => {
                        rgba.extend(
                            luma.data
                                .iter()
                                .zip(alpha.data)
                                .flat_map(|(g, a)| [*g, *g, *g, a]),
                        );
                    }
                    ImageData::Rgb(rgb) => {
                        rgba.extend(
                            rgb.data
                                .as_chunks::<3>()
                                .0
                                .iter()
                                .zip(alpha.data)
                                .flat_map(|([r, g, b], a)| [*r, *g, *b, a]),
                        );
                    }
                }
                (rgba, ImagePixelFormat::Rgba)
            }
        };
        let (data, mut img_width, mut img_height) = if premultiplied {
            (data, new_width, new_height)
        } else if needs_resize && area {
            let mut data = data;
            if matches!(format, ImagePixelFormat::Rgba) {
                // Averaging straight colours would bleed the colour of transparent samples into
                // their neighbours; premultiplied colours count each by its coverage.
                premultiply_rgba(&mut data);
                premultiplied = true;
            }
            area_resize(data, (source_width, source_height), (new_width, new_height), format)
        } else if needs_resize {
            self.resize_image_data(
                data,
                source_width,
                source_height,
                new_width,
                new_height,
                format,
                interpolate,
            )
        } else {
            (data, source_width, source_height)
        };
        if image_byte_len(img_width, img_height, 4, MAX_IMAGE_PIXELS).is_none() {
            self.skip_image(
                "Image resampling failed and the original resolution cannot fit the backend",
            );
            return None;
        }
        let mut additional_transform = Affine::scale_non_uniform(
            source_width as f64 / img_width as f64,
            source_height as f64 / img_height as f64,
        );
        let mut rgba_data = if matches!(format, ImagePixelFormat::Rgba) {
            data
        } else {
            let Some(len) = image_byte_len(img_width, img_height, 4, MAX_IMAGE_PIXELS) else {
                self.skip_image("Image RGBA dimensions exceeded the buffer limit");
                return None;
            };
            let Some(mut rgba) = image_buffer(len) else {
                self.skip_image("Image RGBA buffer could not be allocated");
                return None;
            };
            match format {
                ImagePixelFormat::Luma => rgba.extend(data.iter().flat_map(|g| [*g, *g, *g, 255])),
                ImagePixelFormat::Rgb => rgba.extend(
                    data.as_chunks::<3>()
                        .0
                        .iter()
                        .flat_map(|[r, g, b]| [*r, *g, *b, 255]),
                ),
                ImagePixelFormat::Rgba => {} // Handled above.
            }
            rgba
        };
        if has_alpha && !premultiplied {
            premultiply_rgba(&mut rgba_data);
        }
        // Type 3 glyphs get a transparent two-pixel frame for interpolation. Check the padded
        // RGBA allocation and u16 dimensions too, before narrowing or growing either side.
        if self.in_type3_glyph {
            let frame = 2 * GLYPH_IMAGE_FRAME;
            let (Some(width), Some(height)) = (img_width.checked_add(frame), img_height.checked_add(frame))
            else {
                self.skip_image("Image glyph padding overflowed its dimensions");
                return None;
            };
            let Some(len) = image_byte_len(width, height, 4, MAX_IMAGE_PIXELS) else {
                self.skip_image("Image glyph padding exceeded its buffer limit");
                return None;
            };
            let Some(mut padded) = image_buffer(len) else {
                self.skip_image("Image glyph padding could not be allocated");
                return None;
            };
            let row_len = width as usize * 4; // Checked RGBA length above bounds every row.
            padded.resize(row_len * 2, 0);
            for row in rgba_data.chunks_exact(img_width as usize * 4) {
                padded.extend([0; 8]);
                padded.extend_from_slice(row);
                padded.extend([0; 8]);
            }
            padded.resize(len, 0);
            (img_width, img_height) = (width, height);
            additional_transform *= Affine::translate((-2.0, -2.0));
            may_have_transparency = true;
            rgba_data = padded;
        }
        // The snapped transform draws the raster 1:1, so it holds only if the shrink produced the
        // snapped size. A failed resize hands back the source raster: drawn 1:1 it would come out
        // at its source size, so it keeps the full transform instead.
        let draw_transform = match snapped {
            Some((w, h, draw)) if (img_width, img_height) == (w, h) => draw,
            _ => cur_transform * additional_transform,
        };
        Some(PreparedImage {
            pixels: Arc::new(Pixmap::from_parts_with_opacity(
                bytemuck::cast_vec(rgba_data),
                img_width as u16,
                img_height as u16,
                may_have_transparency,
            )),
            quality,
            transform: draw_transform,
            mask: None,
            kept,
        })
    }

    /// PdfCraft patch (30): the cell pixmap of tiling pattern `t`, `size` pixels drawn at
    /// `initial_transform`; a cell with a `key` is drawn once and then taken from `tiling_cells`.
    /// With it, whether the cell blends (patch (32): `cell_blends`), kept with a cached cell.
    fn tiling_cell(
        &mut self,
        t: &hayro_interpret::pattern::TilingPattern<'_>,
        key: Option<TilingCellKey>,
        size: (u16, u16),
        initial_transform: Affine,
        is_stroke: bool,
    ) -> (Arc<Pixmap>, bool) {
        if let Some(cell) = key.and_then(|key| self.tiling_cells.get(&key)) {
            return cell;
        }
        let mut renderer = Self {
            ctx: budgeted_context(size.0, size.1, derive_settings(self.ctx.render_settings())),
            // PdfCraft patch: a pattern cell is painted as one artwork, so its content is never
            // remapped by the reading-colours setting.
            color_replacement: None,
            in_annotations: false,
            knockout: Vec::new(),
            erasing: false,
            knockout_passes: Vec::new(),
            erase_groups: 0,
            prepared_image: None,
            erased_images: Vec::new(),
            pass_images: None,
            logged_kept_images: HashSet::new(),
            cur_mask: None,
            inside_pattern: true,
            soft_mask_cache: HashMap::default(),
            tiling_cells: TilingCells::default(),
            outline_cache: self.outline_cache.clone(),
            in_type3_glyph: false,
            in_soft_mask: false,
            scaler: self.scaler,
            preview: self.preview,
            image_transparency_stack: Vec::new(),
            ink: InkState::default(),
            cell_blends: false,
            backdrop_tiles: false,
            edges: self.edges,
            warning_sink: self.warning_sink.clone(),
        };
        renderer.ctx.set_aliasing_threshold(self.edges.threshold);
        t.interpret(&mut renderer, initial_transform, is_stroke);
        let mut pix = offscreen_pixmap(size.0, size.1, true);
        renderer.ctx.flush();
        let mut resources = vello_cpu::Resources::default();
        renderer.ctx.render_to_pixmap(&mut resources, &mut pix);
        // PdfCraft patch (79): the opacity belongs in the cell, and `TilingCellKey::opacity`
        // keeps a cell drawn at one `ca`/`CA` from being reused at another.
        apply_tiling_opacity(&mut pix, t.opacity);
        let pix = Arc::new(pix);
        if let Some(key) = key {
            self.tiling_cells.insert(key, pix.clone(), renderer.cell_blends);
        }
        (pix, renderer.cell_blends)
    }

    fn push_clip_path_inner(&mut self, clip_path: &BezPath, fill: FillRule) {
        let old_transform = *self.ctx.transform();

        self.ctx.set_fill_rule(convert_fill_rule(fill));
        self.ctx.set_transform(Affine::IDENTITY);
        // PdfCraft patch (36): see `pixel_clip_rect`.
        match pixel_clip_rect(clip_path) {
            Some(rect) => self.ctx.push_clip_path(&rect.to_path(0.1)),
            None => self.ctx.push_clip_path(clip_path),
        }

        self.ctx.set_transform(old_transform);
    }

    fn draw_pixmap(&mut self, pixmap: Arc<Pixmap>, quality: ImageQuality, transform: Affine) {
        let (width, height) = (pixmap.width(), pixmap.height());
        let image = Image {
            image: ImageSource::Pixmap(pixmap),
            sampler: ImageSampler {
                x_extend: peniko::Extend::Pad,
                y_extend: peniko::Extend::Pad,
                quality,
                alpha: 1.0,
            },
        };

        self.ctx.set_transform(transform);
        self.ctx.set_paint(image);
        self.ctx
            .fill_rect(&Rect::new(0.0, 0.0, width as f64, height as f64));
    }

    /// PdfCraft patch (27): one ink pass of `group` (see [`InkState`]) on a `width` × `height`
    /// canvas whose corner is device point `offset`; `None` when the group holds something the
    /// pass has no tints for.
    fn ink_pass(
        &self,
        group: &hayro_interpret::CmykGroup<'_, '_>,
        pass: InkPass,
        offset: (f64, f64),
        width: u16,
        height: u16,
    ) -> Option<Pixmap> {
        let mut renderer = Self {
            ctx: budgeted_context(width, height, derive_settings(self.ctx.render_settings())),
            color_replacement: None,
            in_annotations: self.in_annotations,
            inside_pattern: self.inside_pattern,
            soft_mask_cache: HashMap::default(),
            tiling_cells: TilingCells::default(),
            outline_cache: self.outline_cache.clone(),
            cur_mask: None,
            in_type3_glyph: false,
            in_soft_mask: false,
            scaler: Scaler::new(ResamplingFunction::CatmullRom),
            preview: self.preview,
            image_transparency_stack: Vec::new(),
            ink: InkState {
                pass: Some(pass),
                unsupported: false,
            },
            cell_blends: false,
            backdrop_tiles: false,
            edges: self.edges,
            warning_sink: self.warning_sink.clone(),
            knockout: Vec::new(),
            erasing: false,
            erase_groups: 0,
            knockout_passes: Vec::new(),
            prepared_image: None,
            erased_images: Vec::new(),
            pass_images: None,
            logged_kept_images: HashSet::new(),
        };
        renderer.ctx.set_aliasing_threshold(self.edges.threshold);
        // The pass draws inside a layer of its own. On the bare canvas, vello_cpu fills a tile
        // that a paint covers completely without the blend mode, so the middle of a group wider
        // than about two tiles lost its blend (#3777).
        renderer.ctx.push_layer(None, None, None, None, None);
        group.interpret(&mut renderer, offset);
        renderer.ctx.pop_layer();
        if renderer.ink.unsupported {
            return None;
        }
        let mut pix = offscreen_pixmap(width, height, false);
        renderer.ctx.flush();
        let mut resources = vello_cpu::Resources::default();
        renderer.ctx.render_to_pixmap(&mut resources, &mut pix);
        Some(pix)
    }

    /// PdfCraft patch (27): rows `offset.1` .. `offset.1 + height` of `group` blended in CMYK, as
    /// a `width` × `height` premultiplied pixmap whose corner is device point `offset`; `None`
    /// when the group holds something a pass has no tints for, or its tints can't be converted.
    fn cmyk_group_band(
        &self,
        group: &hayro_interpret::CmykGroup<'_, '_>,
        offset: (f64, f64),
        width: u16,
        height: u16,
    ) -> Option<Pixmap> {
        let cmy = self.ink_pass(group, InkPass::Cmy, offset, width, height)?;
        let k = self.ink_pass(group, InkPass::K, offset, width, height)?;

        // A tint is a pass's premultiplied colour un-premultiplied and complemented.
        let ink = |premul: u8, alpha: u8| {
            if alpha == 0 {
                return 0;
            }
            let straight = (u32::from(premul) * 255 + u32::from(alpha) / 2) / u32::from(alpha);
            255 - straight.min(255) as u8
        };
        let pixels = usize::from(width) * usize::from(height);
        let mut tints = Vec::with_capacity(pixels * 4);
        for (p, q) in cmy.data().iter().zip(k.data()) {
            // Both passes draw the same shapes at the same opacities, so they cover the same
            // pixels by the same amounts; each pass's own alpha un-premultiplies its colour.
            tints.extend_from_slice(&[ink(p.r, p.a), ink(p.g, p.a), ink(p.b, p.a), ink(q.r, q.a)]);
        }
        let mut rgb = vec![0u8; pixels * 3];
        hayro_interpret::color::cmyk_to_srgb8(&tints, &mut rgb)?;

        let mut result = offscreen_pixmap(width, height, false);
        for ((px, rgb), coverage) in result.data_mut().iter_mut().zip(rgb.chunks_exact(3)).zip(cmy.data()) {
            let a = u32::from(coverage.a);
            let premul = |v: u8| ((u32::from(v) * a + 127) / 255) as u8;
            *px = PremulRgba8 { r: premul(rgb[0]), g: premul(rgb[1]), b: premul(rgb[2]), a: coverage.a };
        }
        Some(result)
    }

    /// PdfCraft patch: remaps a solid paint colour through `color_replacement`, if one is
    /// set. `Paint::Pattern` (images, shadings, tiling patterns) always passes through
    /// untouched.
    fn replaced<'a>(&self, paint: &Paint<'a>, is_text: bool) -> Paint<'a> {
        let Some(replacement) = self.color_replacement else {
            return paint.clone();
        };
        // PdfCraft patch (17): annotations keep the colours they were given; reading colours
        // replace document colours only (issue #1548).
        if self.in_annotations {
            return paint.clone();
        }
        match paint {
            Paint::Color(c) => {
                let mapped = replacement.map(c.to_rgba().to_rgba8(), is_text);
                let rgba = hayro_interpret::color::AlphaColor::from_rgba8(
                    mapped[0], mapped[1], mapped[2], mapped[3],
                );
                Paint::Color(Color::from_rgba(rgba))
            }
            other => other.clone(),
        }
    }

    /// The device-space area a shading painted on `path` covers: the path's bounding box, with
    /// the stroke width around it for a stroke, on the canvas.
    fn shading_bbox(&self, path: &BezPath, is_stroke: bool) -> Rect {
        let path_transform = self.ctx.transform();
        let mut bbox = (*path_transform * path.clone()).bounding_box();
        if is_stroke {
            // Try to account for stroke in bbox.
            let (a1, a2) = x_y_advances(path_transform);
            let factor = a1.length().max(a2.length()) * self.ctx.stroke().width;
            bbox = bbox.inflate(factor, factor);
        }
        bbox.intersect(Rect::new(
            0.0,
            0.0,
            self.ctx.width() as f64,
            self.ctx.height() as f64,
        ))
    }

    #[must_use]
    fn set_paint(&mut self, paint: &Paint<'_>, path: &BezPath, is_stroke: bool) -> PaintSetup {
        // PdfCraft patch (32): set again by a tiling pattern whose cell blends.
        self.backdrop_tiles = false;
        // PdfCraft patch (22): in a knockout erase pass every paint clears what is under its
        // shape (a transparent fill with `Compose::Copy`, weighted by coverage).
        let element_mode = self.knockout_pass().map(|pass| pass.element_mode);
        let other_pass =
            !self.erasing && element_mode.is_some_and(|mode| self.knockout_pass_skips(mode));
        if self.erasing || other_pass {
            if is_shading(paint) {
                self.knockout_shading(paint, path, is_stroke, false);
                return PaintSetup::Nothing;
            }
            self.ctx.set_blend_mode(knockout_blend_mode());
            self.ctx.set_paint(AlphaColor::<Srgb>::new([0.0, 0.0, 0.0, 0.0]));
            return PaintSetup::Clip(None);
        }
        if self.in_knockout() && is_shading(paint) {
            self.knockout_shading(paint, path, is_stroke, true);
            return PaintSetup::Nothing;
        }
        self.paint_setup(paint, path, is_stroke)
    }

    /// PdfCraft patch (26): a shading in a knockout group replaces what is under it where it
    /// paints, which a mesh's triangles or the shading's `/BBox` may make less than the path,
    /// so it can't be copied over the path like other paints. The shading at full opacity,
    /// composited with `Compose::DestOut`, clears its shape; then, when `paint_it`, the shading
    /// is painted over the cleared area. A shading that paints nothing clears nothing. The
    /// caller paints nothing more.
    fn knockout_shading(&mut self, paint: &Paint<'_>, path: &BezPath, is_stroke: bool, paint_it: bool) {
        let PaintSetup::Clip(clip) = self.paint_setup(&shape_of(paint), path, is_stroke) else { return };
        if let Some(clip) = clip.as_ref() {
            self.push_clip_path_inner(clip, FillRule::NonZero);
        }
        self.ctx.set_blend_mode(peniko::BlendMode::new(Mix::Normal, Compose::DestOut));
        self.draw_shape(path, is_stroke);
        if paint_it && let PaintSetup::Clip(_) = self.paint_setup(paint, path, is_stroke) {
            self.ctx.set_blend_mode(peniko::BlendMode::new(Mix::Normal, Compose::SrcOver));
            self.draw_shape(path, is_stroke);
        }
        if clip.is_some() {
            self.ctx.pop_clip_path();
        }
        self.ctx.set_blend_mode(knockout_blend_mode());
    }

    /// PdfCraft patch (32): whether a tiling pattern set up now may draw its cell over the
    /// backdrop (`backdrop_tiles`). In a knockout group or its passes every element replaces
    /// what is under it, so there the cell keeps the image paint.
    fn may_draw_tiles_on_backdrop(&self) -> bool {
        !self.erasing && !self.in_knockout() && self.knockout_passes.is_empty() && self.ink.pass.is_none()
    }

    /// PdfCraft patch (32): paints `shape` (in user space under `transform`; filled with
    /// `fill_rule`, or stroked with the context's stroke when `is_stroke`) with tiling pattern
    /// `paint` by drawing the pattern's cell again in every tile the shape reaches, straight over
    /// what is under it. ISO 32000-2 §11.6.7 treats a tiling pattern's definition as a
    /// non-isolated, non-knockout group, "as if the pattern definition were re-executed
    /// independently for each tile, taking into account the colour of the backdrop" (NOTE 1),
    /// so a blend mode inside the cell blends with the page. The cell pixmap, drawn on a
    /// transparent canvas, is the isolated shortcut that NOTE 1 allows only for cells painted
    /// entirely with Normal. When the fill or stroke itself composites with a blend mode or a
    /// soft mask, the tiles are drawn in a layer carrying those.
    ///
    /// Returns `false`, having drawn nothing, when the paint isn't a tiling pattern, the
    /// geometry is degenerate, or the shape reaches more than [`MAX_BACKDROP_TILES`] tiles; the
    /// caller then paints the cell pixmap already set up.
    fn draw_tiles_on_backdrop(&mut self, paint: &Paint<'_>, shape: &BezPath, transform: Affine, fill_rule: FillRule, is_stroke: bool) -> bool {
        let Paint::Pattern(pattern) = paint else { return false };
        let Pattern::Tiling(t) = pattern.as_ref() else { return false };
        // PdfCraft patch (79): a pattern set under a fill or stroke opacity below 1 keeps the cell
        // pixmap, which carries it (`apply_tiling_opacity`). Tiles drawn over the backdrop would
        // need that opacity on a group that still blends with the backdrop, and a layer here is
        // isolated: its cell would blend with nothing.
        if t.opacity < 1.0 {
            return false;
        }
        let (clip, clip_rule) = if is_stroke {
            let scale = f64::from(max_factor(&transform));
            if !scale.is_finite() || scale <= 0.0 {
                return false;
            }
            let outline = kurbo::stroke(shape.iter(), self.ctx.stroke(), &kurbo::StrokeOpts::default(), 0.25 / scale);
            (transform * outline, FillRule::NonZero)
        } else {
            (transform * shape.clone(), fill_rule)
        };
        let canvas = Rect::new(0.0, 0.0, f64::from(self.ctx.width()), f64::from(self.ctx.height()));
        let area = clip.bounding_box().intersect(canvas);
        if area.width() <= 0.0 || area.height() <= 0.0 {
            // Nothing of the shape is on the canvas.
            return true;
        }
        if !(t.matrix.determinant().abs() > 1e-12) {
            return false;
        }
        // The area in pattern space, and the lattice indices of the tiles whose `/BBox` reaches
        // it. A negative step gives the same lattice (ISO 32000-2 §8.7.3.1, Table 74).
        let reach = t.matrix.inverse().transform_rect_bbox(area);
        let (xs, ys) = (f64::from(t.x_step).abs(), f64::from(t.y_step).abs());
        let bbox = t.bbox;
        // Tile `i` spans `bbox.x0 + i xs ..= bbox.x1 + i xs`.
        let i0 = ((reach.x0 - bbox.x1) / xs).ceil();
        let i1 = ((reach.x1 - bbox.x0) / xs).floor();
        let j0 = ((reach.y0 - bbox.y1) / ys).ceil();
        let j1 = ((reach.y1 - bbox.y0) / ys).floor();
        if i1 < i0 || j1 < j0 {
            // No tile reaches the area.
            return true;
        }
        let tiles = (i1 - i0 + 1.0) * (j1 - j0 + 1.0);
        if !tiles.is_finite() || tiles > f64::from(MAX_BACKDROP_TILES) {
            return false;
        }
        // An index past what `f64` holds exactly (a pattern matrix translated far away) would
        // place the tiles wrongly, or saturate in the cast below and draw them off the canvas.
        if [i0, i1, j0, j1].iter().any(|index| index.abs() > MAX_TILE_INDEX) {
            return false;
        }
        // At most `MAX_BACKDROP_TILES` (checked above), so the cast is exact.
        if !take_backdrop_tiles(tiles as u32) {
            return false;
        }

        let outer = self.ctx.save_current_state();
        let outer_mask = self.cur_mask.clone();
        let (inside_pattern, color_replacement) = (self.inside_pattern, self.color_replacement);
        let blend = self.ctx.blend_mode();
        let layered = blend != peniko::BlendMode::default() || outer_mask.is_some();
        // The shape bounds the tiles with its anti-aliased edge, as the fill or stroke would
        // have painted it: `push_clip_path_inner` widens a rectangle to whole pixels, which is
        // right for a clipping path (patch 36) and not for the painted shape.
        let shape_transform = *self.ctx.transform();
        self.ctx.set_fill_rule(convert_fill_rule(clip_rule));
        self.ctx.set_transform(Affine::IDENTITY);
        self.ctx.push_clip_path(&clip);
        self.ctx.set_transform(shape_transform);
        if layered {
            self.ctx.push_layer(None, Some(blend), None, outer_mask.clone(), None);
            self.ctx.reset_mask();
            self.cur_mask = None;
        }
        // The cell starts from the default transparency parameters (§11.6.7).
        self.ctx.set_blend_mode(peniko::BlendMode::default());
        let cell_start = self.ctx.save_current_state();
        self.inside_pattern = true;
        // A pattern cell is painted as one artwork (see the cell pixmap's renderer).
        self.color_replacement = None;
        // Finite whole numbers within `MAX_TILE_INDEX`, at most `MAX_BACKDROP_TILES` apart each
        // way (checked above).
        let (i0, i1, j0, j1) = (i0 as i64, i1 as i64, j0 as i64, j1 as i64);
        for j in j0..=j1 {
            for i in i0..=i1 {
                let offset = Affine::translate((i as f64 * xs, j as f64 * ys));
                t.interpret(self, t.matrix * offset, is_stroke);
                self.ctx.restore_state(cell_start.clone());
                self.cur_mask = None;
            }
        }
        if layered {
            self.ctx.pop_layer();
        }
        self.ctx.pop_clip_path();
        self.ctx.restore_state(outer);
        self.cur_mask = outer_mask;
        self.inside_pattern = inside_pattern;
        self.color_replacement = color_replacement;
        true
    }

    fn draw_shape(&mut self, path: &BezPath, is_stroke: bool) {
        if is_stroke {
            self.ctx.stroke_path(path);
        } else {
            self.ctx.fill_path(path);
        }
    }

    /// The paint `paint` draws on `path` with, set on the context (see [`PaintSetup`]).
    fn paint_setup(&mut self, paint: &Paint<'_>, path: &BezPath, is_stroke: bool) -> PaintSetup {
        let mut paint_transform = Affine::IDENTITY;
        let mut clip_path = None;
        // PdfCraft patch (19): `Extend::Repeat` tiles the texture over the path; a mesh texture
        // covers its triangles alone and must not repeat outside them.
        let mut extend = peniko::Extend::Repeat;

        // PdfCraft patch (27): an ink pass paints tints, and has none for a pattern.
        if let Some(pass) = self.ink.pass {
            let color = match paint {
                Paint::Color(c) => self.ink.paint(pass, c),
                Paint::Pattern(_) => {
                    self.ink.unsupported = true;
                    AlphaColor::TRANSPARENT
                }
            };
            self.ctx.set_paint_transform(Affine::IDENTITY);
            self.ctx.set_paint(color);
            return PaintSetup::Clip(None);
        }

        let paint: PaintType = match paint.clone() {
            Paint::Color(c) => {
                let c = c.to_rgba().to_rgba8();
                AlphaColor::from_rgba8(c[0], c[1], c[2], c[3]).into()
            }
            Paint::Pattern(p) => {
                // PdfCraft patch (30): a copy, so a tiling cell can be drawn and kept on `self`.
                let current_transform = *self.ctx.transform();
                let path_transform = &current_transform;

                match *p {
                    Pattern::Shading(s) => {
                        clip_path = s.shading.clip_path.clone();
                        let mut bbox = self.shading_bbox(path, is_stroke);

                        // PdfCraft patch: mesh shadings are sampled only inside `bbox` (and a
                        // pixel around it: texels at a fractional edge look one pixel further).
                        let encoded = s.encode_within(Some(bbox.inflate(1.0, 1.0)));

                        // PdfCraft patch (19): a mesh paints only where its triangles are. The
                        // texture below used to cover the whole path (the canvas, for `sh`)
                        // and was sampled pixel by pixel: 310 one-triangle meshes on a plan
                        // cost 310 full tiles per tile, and the watchdog gave the page up. It
                        // now covers the triangles alone (a pixel around them, which stays
                        // transparent and is what `Extend::Pad` repeats), and a mesh with no
                        // triangle on the canvas paints nothing at all.
                        if encoded.extent.is_some() {
                            let Some(area) = mesh_area(bbox, &encoded) else {
                                return PaintSetup::Nothing;
                            };
                            bbox = area;
                            extend = peniko::Extend::Pad;
                        }

                        // PdfCraft patch (backport of hayro 0.8): axial and radial shadings
                        // become native gradients instead of a texture sampled pixel by pixel.
                        // Upstream also shifts by half a pixel for vello_cpu 0.3; 0.0.8 already
                        // evaluates gradients at pixel centres, like the texture below.
                        // PdfCraft patch (#2128): vello_cpu 0.0.8 copies an opaque gradient
                        // over fully covered tiles without applying the mask or blend mode, and
                        // a gradient can't be flagged transparent like the texture below, so
                        // under a soft mask or blend mode the shading is sampled instead.
                        if !self.force_images_may_have_transparency()
                            && let Some(native) =
                                encoded.as_svg_gradient(bbox, NATIVE_GRADIENT_TOLERANCE)
                        {
                            self.ctx
                                .set_paint_transform(path_transform.inverse() * native.transform);
                            self.ctx.set_paint(native_gradient(native));
                            return PaintSetup::Clip(clip_path);
                        }

                        let (image, width, height, transform, may_have_transparency) =
                            render_shading_texture(bbox, &encoded);
                        let may_have_transparency =
                            may_have_transparency || self.force_images_may_have_transparency();
                        paint_transform = path_transform.inverse() * transform;

                        let pixmap = Pixmap::from_parts_with_opacity(
                            image,
                            width as u16,
                            height as u16,
                            may_have_transparency,
                        );

                        let image = Image {
                            image: ImageSource::Pixmap(Arc::new(pixmap)),
                            sampler: ImageSampler {
                                x_extend: extend,
                                y_extend: extend,
                                quality: ImageQuality::Medium,
                                alpha: 1.0,
                            },
                        };

                        PaintType::Image(image)
                    }
                    Pattern::Tiling(t) => {
                        const MAX_PIXMAP_SIZE: f32 = 3000.0;
                        // TODO: Raise this limit and perform downsampling if reached
                        // (see pdftc_100k_0138.pdf).
                        const MIN_PIXMAP_SIZE: f32 = 1.0;

                        let bbox = t.bbox;
                        let max_x_scale = MAX_PIXMAP_SIZE / bbox.width() as f32;
                        let min_x_scale = MIN_PIXMAP_SIZE / bbox.width() as f32;
                        let max_y_scale = MAX_PIXMAP_SIZE / bbox.height() as f32;
                        let min_y_scale = MIN_PIXMAP_SIZE / bbox.height() as f32;

                        let (mut xs, mut ys) = {
                            let (x, y) = x_y_advances(&(t.matrix));
                            (x.length() as f32, y.length() as f32)
                        };
                        xs = xs.max(min_x_scale).min(max_x_scale);
                        ys = ys.max(min_y_scale).min(max_y_scale);
                        // PdfCraft patch (20): a step too large for a cell pixmap, where what is
                        // painted can only show the first cell (PowerPoint writes `/XStep
                        // 2147480100` for a picture fill drawn once, #3349): the cell's `/BBox` is
                        // drawn at full scale with a transparent border and padded, not tiled.
                        // Shrinking the cell to fit the step left a picture under one pixel.
                        // How far a stroke's paint reaches past the path, miters included, in
                        // device pixels: the most the transform stretches any direction (a skew
                        // stretches some further than either axis), times the reach.
                        let reach = if is_stroke {
                            path_transform.spectral_norm() * stroke_reach(self.ctx.stroke())
                        } else {
                            0.0
                        };
                        if usable_cell_scale(xs, ys)
                            && (xs * t.x_step.abs() > MAX_PIXMAP_SIZE || ys * t.y_step.abs() > MAX_PIXMAP_SIZE)
                            && shows_one_cell(&t.matrix, path_transform, path, reach, bbox, t.x_step, t.y_step)
                        {
                            const BORDER: f64 = 1.0;
                            let pix_width = ((bbox.width() as f32 * xs).ceil() as u16).saturating_add(2);
                            let pix_height = ((bbox.height() as f32 * ys).ceil() as u16).saturating_add(2);
                            let initial_transform = Affine::translate((BORDER, BORDER))
                                * Affine::scale_non_uniform(xs as f64, ys as f64)
                                * Affine::translate((-bbox.x0, -bbox.y0));
                            let key = t.is_coloured().then(|| TilingCellKey {
                                instance: t.instance(),
                                one_cell: true,
                                is_stroke,
                                pixels: (pix_width, pix_height),
                                scale: (u64::from(xs.to_bits()), u64::from(ys.to_bits())),
                                opacity: u64::from(t.opacity.to_bits()),
                            });
                            let (pix, blends) = self.tiling_cell(&t, key, (pix_width, pix_height), initial_transform, is_stroke);
                            // PdfCraft patch (32): see `backdrop_tiles`.
                            self.backdrop_tiles = blends && self.may_draw_tiles_on_backdrop();
                            paint_transform = path_transform.inverse() * t.matrix * initial_transform.inverse();
                            let image = Image {
                                image: ImageSource::Pixmap(pix),
                                sampler: ImageSampler {
                                    x_extend: peniko::Extend::Pad,
                                    y_extend: peniko::Extend::Pad,
                                    quality: ImageQuality::Medium,
                                    alpha: 1.0,
                                },
                            };
                            self.ctx.set_paint_transform(paint_transform);
                            self.ctx.set_paint(PaintType::Image(image));
                            return PaintSetup::Clip(clip_path);
                        }
                        // PdfCraft patch: the cell pixmap is `step × scale` pixels, which only the
                        // u16 cast below bounded (a fuzzed /XStep far beyond /BBox gave 65535² cells).
                        xs = tiling_cell_scale(xs, t.x_step, MAX_PIXMAP_SIZE);
                        ys = tiling_cell_scale(ys, t.y_step, MAX_PIXMAP_SIZE);

                        // PdfCraft patch (25): the cell pixmap repeats every `pix_width` pixels,
                        // so one step must be exactly that many pixels. The cell is drawn at the
                        // scale that makes it so, and the paint transform below maps the pixmap
                        // back onto pattern space: cells sit at whole multiples of the step at
                        // any device scale. Drawing at the unrounded scale repeated the cell a
                        // fraction of a pixel too early or late, and the error grew with every
                        // step away from the pattern's origin.
                        let (pix_width, xs) = tiling_cell_pixels(xs, t.x_step, MAX_PIXMAP_SIZE);
                        let (pix_height, ys) = tiling_cell_pixels(ys, t.y_step, MAX_PIXMAP_SIZE);

                        let scaled_width = bbox.width() * xs;
                        let scaled_height = bbox.height() * ys;

                        let mut initial_transform = Affine::scale_non_uniform(xs, ys)
                            * Affine::translate((-bbox.x0, -bbox.y0));
                        // PdfCraft patch (30): a coloured cell is drawn once per setting and scale.
                        let key = t.is_coloured().then(|| TilingCellKey {
                            instance: t.instance(),
                            one_cell: false,
                            is_stroke,
                            pixels: (pix_width, pix_height),
                            scale: (xs.to_bits(), ys.to_bits()),
                            // PdfCraft patch (79): the cell carries the opacity it was drawn at.
                            opacity: u64::from(t.opacity.to_bits()),
                        });
                        let (pix, blends) = self.tiling_cell(&t, key, (pix_width, pix_height), initial_transform, is_stroke);
                        // PdfCraft patch (32): see `backdrop_tiles`.
                        self.backdrop_tiles = blends && self.may_draw_tiles_on_backdrop();

                        // TODO: Fix these
                        if t.x_step < 0.0 {
                            initial_transform *=
                                Affine::new([-1.0, 0.0, 0.0, 1.0, scaled_width, 0.0]);
                        }

                        if t.y_step < 0.0 {
                            initial_transform *=
                                Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, scaled_height]);
                        }

                        paint_transform =
                            path_transform.inverse() * t.matrix * initial_transform.inverse();

                        let image = Image {
                            image: ImageSource::Pixmap(pix),
                            sampler: ImageSampler {
                                x_extend: peniko::Extend::Repeat,
                                y_extend: peniko::Extend::Repeat,
                                quality: ImageQuality::Medium,
                                alpha: 1.0,
                            },
                        };

                        PaintType::Image(image)
                    }
                }
            }
        };

        self.ctx.set_paint_transform(paint_transform);
        self.ctx.set_paint(paint);

        PaintSetup::Clip(clip_path)
    }

    fn stroke_path(
        &mut self,
        path: &BezPath,
        transform: Affine,
        paint: &Paint<'_>,
        stroke_props: &StrokeProps,
        is_text: bool,
    ) {
        self.ctx.set_transform(transform);
        let reach = self.set_stroke_properties(stroke_props, is_text, path);
        // PdfCraft patch: see `may_paint_canvas`.
        if !may_paint_canvas(path, transform, reach, self.ctx.width(), self.ctx.height()) {
            return;
        }

        // PdfCraft patch: apply the reading-colours mapping before painting.
        let paint = self.replaced(paint, is_text);
        let PaintSetup::Clip(clip_path) = self.set_paint(&paint, path, true) else { return };
        // PdfCraft patch (32): a tiling cell that blends is drawn over the backdrop.
        if self.backdrop_tiles && self.draw_tiles_on_backdrop(&paint, path, transform, FillRule::NonZero, true) {
            return;
        }
        if let Some(clip_path) = clip_path.as_ref() {
            self.push_clip_path_inner(clip_path, FillRule::NonZero);
        }
        self.ctx.stroke_path(path);
        if clip_path.is_some() {
            self.ctx.pop_clip_path();
        }
    }

    fn fill_path(
        &mut self,
        path: &BezPath,
        transform: Affine,
        paint: &Paint<'_>,
        fill_rule: FillRule,
        // PdfCraft patch: distinguishes glyph fills from plain line art for the
        // reading-colours mapping.
        is_text: bool,
    ) {
        self.ctx.set_fill_rule(convert_fill_rule(fill_rule));
        self.ctx.set_transform(transform);
        // PdfCraft patch: see `may_paint_canvas`.
        if !may_paint_canvas(path, transform, 0.0, self.ctx.width(), self.ctx.height()) {
            return;
        }

        // PdfCraft patch: apply the reading-colours mapping before painting.
        let paint = self.replaced(paint, is_text);
        let PaintSetup::Clip(clip_path) = self.set_paint(&paint, path, false) else { return };
        // PdfCraft patch (32): a tiling cell that blends is drawn over the backdrop.
        if self.backdrop_tiles && self.draw_tiles_on_backdrop(&paint, path, transform, fill_rule, false) {
            return;
        }
        if let Some(clip_path) = clip_path.as_ref() {
            self.push_clip_path_inner(clip_path, fill_rule);
        }

        self.ctx.fill_path(path);

        if clip_path.is_some() {
            self.ctx.pop_clip_path();
        }
    }

    fn fill_glyph<'a>(
        &mut self,
        glyph: &Glyph<'a>,
        transform: Affine,
        glyph_transform: Affine,
        paint: &Paint<'a>,
    ) {
        match glyph {
            Glyph::Outline(o) => {
                let base_outline = self.cached_outline(o);

                self.fill_path(
                    base_outline.as_ref(),
                    transform * glyph_transform,
                    paint,
                    FillRule::NonZero,
                    // PdfCraft patch: glyph outlines are text for the reading-colours mapping.
                    true,
                );
            }
            Glyph::Type3(s) => {
                // PdfCraft patch: a type 3 glyph's content stream keeps painting as line art
                // (its internal ops reach `fill_path`/`stroke_path` with `is_text: false`), so
                // reading colours remap it only when line-art replacement is on.
                // A glyph can show another one, so the flag is restored rather than cleared:
                // the rest of the outer glyph keeps glyph rules (its forms are not culled, and
                // its strokes and images use the glyph line-width floor and resampling).
                let in_type3_glyph = std::mem::replace(&mut self.in_type3_glyph, true);
                s.interpret(self, transform, glyph_transform, paint);
                self.in_type3_glyph = in_type3_glyph;
            }
        }
    }

    fn stroke_glyph<'a>(
        &mut self,
        glyph: &Glyph<'a>,
        transform: Affine,
        glyph_transform: Affine,
        paint: &Paint<'a>,
        stroke_props: &StrokeProps,
    ) {
        match glyph {
            Glyph::Outline(o) => {
                let base_outline = self.cached_outline(o);

                self.stroke_path(
                    &(glyph_transform * base_outline.as_ref().clone()),
                    transform,
                    paint,
                    stroke_props,
                    true,
                );
            }
            Glyph::Type3(s) => {
                s.interpret(self, transform, glyph_transform, paint);
            }
        }
    }

    fn cached_outline(&self, glyph: &hayro_interpret::font::OutlineGlyph) -> Rc<BezPath> {
        let id = glyph.identifier().cache_key();

        if let Some(path) = self.outline_cache.borrow().get(&id) {
            return path.clone();
        }

        let path = Rc::new(glyph.outline());
        self.outline_cache.borrow_mut().insert(id, path.clone());
        path
    }

    fn force_images_may_have_transparency(&self) -> bool {
        self.cur_mask.is_some()
            || self
                .image_transparency_stack
                .last()
                .copied()
                .unwrap_or(false)
            || self.ctx.blend_mode() != peniko::BlendMode::default()
    }
}

impl<'a> Device<'a> for Renderer {
    // PdfCraft patch (34): once a path was left out for want of coverage, every later one is
    // too (`room_for_path` asks room for a whole canvas), so nothing more would show.
    fn out_of_room(&self) -> bool {
        self.ctx.coverage_full()
    }

    // Craft patch (viewport cull): the canvas is all a page's render shows. Left out: an ink
    // pass, which records whether the group holds anything it has no tints for, wherever it is
    // placed; a Type 3 glyph, whose `/FontBBox` need not bound what its procedure draws; a soft
    // mask, which keeps the area of the content that set it (so a mask a glyph sets needs this
    // opt-out too); and a pattern cell, as a precaution: its area is its own `/BBox` in its
    // CTM's space, so no test needs that opt-out.
    fn culls_outside_view(&mut self) -> bool {
        self.ink.pass.is_none()
            && !self.inside_pattern
            && !self.in_type3_glyph
            && !self.in_soft_mask
    }

    fn draw_image(&mut self, image: hayro_interpret::Image<'a, '_>, mut transform: Affine) {
        // Taken before anything returns, so no later image is drawn with it.
        let knockout_prepared = self.prepared_image.take();
        // PdfCraft patch (27): an image's pixels are converted to RGB before they reach the
        // device, so an ink pass has no tints for them; the group is drawn as before.
        if self.ink.pass.is_some() {
            self.ink.unsupported = true;
            return;
        }
        // PdfCraft patch (22): an erase pass paints nothing; an unmasked image's rectangle was
        // cleared by `knockout_shape`, and a masked image's shape is left alone.
        if self.erasing {
            return;
        }
        let Some((target_width, target_height)) =
            self.image_draw_size(image.width(), image.height(), transform)
        else {
            return;
        };
        self.ctx.set_paint_transform(Affine::IDENTITY);
        self.ctx.set_aliasing_threshold(IMAGE_ALIASING_THRESHOLD);

        match image {
            hayro_interpret::Image::Stencil(s) => {
                s.with_stencil(
                    |stencil, paint| {
                        transform *= Affine::scale_non_uniform(
                            stencil.scale_factors.0 as f64,
                            stencil.scale_factors.1 as f64,
                        );

                        // PdfCraft patch: a stencil mask is line art in disguise, so its solid
                        // paint goes through the reading-colours mapping (line-art gate) like
                        // every other solid fill; baked in raw, its ink would stay at its
                        // original colour and vanish into a mapped background.
                        let paint = &self.replaced(paint, false);
                        match paint {
                            Paint::Color(c) => {
                                let color = c.to_rgba().to_rgba8();
                                let [r, g, b, alpha] = color;
                                let Some(rgb_bytes) = self.stencil_ink(&stencil, [r, g, b], &transform, self.in_type3_glyph) else {
                                    return;
                                };

                                let blend_mode = self.ctx.blend_mode();
                                let push_layer =
                                    alpha != 255 || blend_mode != peniko::BlendMode::default();
                                self.ctx.set_transform(transform);
                                if push_layer {
                                    self.ctx.push_layer(
                                        None,
                                        Some(blend_mode),
                                        Some(alpha as f32 / 255.0),
                                        None,
                                        None,
                                    );
                                }
                                let old_rule = *self.ctx.fill_rule();
                                self.ctx.set_fill_rule(Fill::NonZero);

                                let rgb_data = ImageData::Rgb(RgbData {
                                    data: rgb_bytes,
                                    width: stencil.width,
                                    height: stencil.height,
                                    interpolate: stencil.interpolate,
                                    one_bit: stencil.one_bit,
                                    scale_factors: stencil.scale_factors,
                                });
                                self.draw_image(rgb_data, Some(stencil));

                                if push_layer {
                                    self.ctx.pop_layer();
                                }

                                self.ctx.set_fill_rule(old_rule);
                            }
                            Paint::Pattern(_) => {
                                let stencil_rect = Rect::new(
                                    0.0,
                                    0.0,
                                    stencil.width as f64,
                                    stencil.height as f64,
                                );
                                // Without a glyph's frame, as it is drawn below.
                                let Some(white) = self.stencil_ink(&stencil, [255; 3], &transform, false) else {
                                    return;
                                };
                                // PdfCraft patch (30): under a clip of the stencil's device
                                // rectangle, the pattern is painted into a layer of its own and
                                // cut to the stencil by a layer holding the stencil, composited
                                // with `Compose::DestIn`; a layer is only as large as the clip,
                                // so a draw costs what its rectangle covers. A luminance mask
                                // (which vello_cpu only takes at canvas size) cost a
                                // canvas-sized render, mask and composite per draw: a page of
                                // 73,047 patterned 16 × 16 stencils took minutes. The clip is
                                // padded past the rectangle so that a stencil snapped to whole
                                // device pixels lies inside it; the cut clears the padding.
                                let device_rect = (transform * stencil_rect.to_path(0.1))
                                    .bounding_box()
                                    .inflate(2.0, 2.0);
                                if ![device_rect.x0, device_rect.y0, device_rect.x1, device_rect.y1]
                                    .iter()
                                    .all(|v| v.is_finite())
                                {
                                    log::warn!("Stencil mask has an invalid transform; image skipped");
                                    return;
                                }
                                let layer_clip = device_rect.to_path(0.1);
                                let blend_mode = self.ctx.blend_mode();
                                self.ctx.set_transform(Affine::IDENTITY);
                                self.ctx.push_clip_layer(&layer_clip);
                                // Unclipped, so isolated: a layer with only a clip draws
                                // straight into what is under it, which the cut would clear.
                                self.ctx.push_layer(None, Some(blend_mode), None, None, None);
                                self.ctx.set_transform(transform);

                                // PdfCraft patch: a stencil mask is painted with the fill
                                // (non-stroking) paint; `true` drew an uncoloured tiling pattern
                                // in its stroke colour (black by default) (#2975).
                                if let PaintSetup::Clip(clip_path) =
                                    self.set_paint(paint, &stencil_rect.to_path(0.1), false)
                                {
                                    if let Some(clip_path) = clip_path.as_ref() {
                                        self.push_clip_path_inner(clip_path, FillRule::NonZero);
                                    }
                                    self.ctx.fill_rect(&stencil_rect);
                                    if clip_path.is_some() {
                                        self.ctx.pop_clip_path();
                                    }
                                }

                                // The stencil, as white ink under its own coverage, keeps the
                                // pattern where it paints and clears the rest of the clip.
                                let paint_blend = self.ctx.blend_mode();
                                self.ctx.set_blend_mode(peniko::BlendMode::default());
                                // The pattern left its own paint transform, which would place
                                // the stencil's pixels.
                                self.ctx.set_paint_transform(Affine::IDENTITY);
                                self.ctx.push_blend_layer(peniko::BlendMode::new(
                                    Mix::Normal,
                                    Compose::DestIn,
                                ));
                                self.ctx.set_transform(transform);
                                // The coverage is drawn as a stencil outside a Type 3 glyph is:
                                // a glyph's image rules (nearest shrink, padded frame) are for
                                // the glyph's own images.
                                let in_type3_glyph = std::mem::replace(&mut self.in_type3_glyph, false);
                                self.draw_image(
                                    ImageData::Rgb(RgbData {
                                        data: white,
                                        width: stencil.width,
                                        height: stencil.height,
                                        interpolate: stencil.interpolate,
                                        one_bit: stencil.one_bit,
                                        scale_factors: stencil.scale_factors,
                                    }),
                                    Some(stencil),
                                );
                                self.in_type3_glyph = in_type3_glyph;
                                self.ctx.pop_layer();
                                self.ctx.set_blend_mode(paint_blend);

                                self.ctx.pop_layer();
                                self.ctx.pop_layer();
                            }
                        };
                    },
                    Some((target_width, target_height)),
                );
            }
            hayro_interpret::Image::Raster(r) => {
                let prepared = match knockout_prepared {
                    Some(prepared) => prepared,
                    None => self.prepare_drawn_raster(&r, transform, (target_width, target_height)),
                };
                if let Some(mut prepared) = prepared {
                    prepared.kept = prepared.kept && self.logged_kept_images.insert(image_placement(&r, transform));
                    self.draw_prepared_image(prepared);
                }
            }
        }

        // Craft patch (hard edges): back to this renderer's edges.
        self.ctx.set_aliasing_threshold(self.edges.threshold);
    }

    fn push_clip_path(&mut self, clip_path: &ClipPath) {
        self.push_clip_path_inner(&clip_path.path, clip_path.fill);
    }

    /// PdfCraft patch (27): a nested group blending in another space can't be drawn in a pass.
    fn group_blends_outside_device_cmyk(&mut self) {
        if self.ink.pass.is_some() {
            self.ink.unsupported = true;
        }
    }

    /// PdfCraft patch (27), with hayro-interpret patch (70): an isolated group that blends in
    /// `DeviceCMYK` (ISO 32000-2 §11.3.4). Its contents are drawn twice on canvases of their own,
    /// as cyan-magenta-yellow and as black (see [`InkState`]), and the tints those passes leave
    /// are converted to RGB through the CMYK profile solid CMYK colour is drawn with. The
    /// result goes into the layer the interpreter pushed for the group, which composites it
    /// with the group's opacity, soft mask and blend mode as before. Declined (and so drawn as
    /// before) under reading colours, inside a pass (a nested group then blends in the pass's
    /// own CMYK), while erasing for a knockout group (the contents must clear, not paint), and
    /// for contents a pass has no tints for.
    fn draw_isolated_cmyk_group(&mut self, group: &hayro_interpret::CmykGroup<'a, '_>) -> bool {
        if self.color_replacement.is_some() || self.ink.pass.is_some() || self.erasing {
            return false;
        }
        let canvas = Rect::new(0.0, 0.0, f64::from(self.ctx.width()), f64::from(self.ctx.height()));
        let area = group.device_bbox().intersect(canvas);
        if !(area.width() > 0.0 && area.height() > 0.0) {
            // Nothing of the group is on the canvas (a NaN box lands here too).
            return true;
        }
        let (x0, y0) = (area.x0.floor(), area.y0.floor());
        // Within the canvas, so the sides fit its u16 ones.
        let width = (area.x1.ceil() - x0) as u16;
        let height = (area.y1.ceil() - y0) as u16;
        if width == 0 || height == 0 {
            return true;
        }
        // Bands of whole rows, each within the band size: a group of any size blends in CMYK.
        // Every band is blended before any is drawn, so a group a pass has no tints for in one
        // band is drawn as before, whole.
        let band = (CMYK_BAND_PIXELS.with(std::cell::Cell::get) / u64::from(width)).clamp(1, u64::from(height));
        // At most `height`, so it fits a u16.
        let band = band as u16;
        let mut result = offscreen_pixmap(width, height, false);
        let row = usize::from(width);
        let mut top = 0u16;
        while top < height {
            let rows = band.min(height - top);
            let Some(piece) = self.cmyk_group_band(group, (x0, y0 + f64::from(top)), width, rows) else {
                return false;
            };
            let start = usize::from(top) * row;
            let Some(dest) = result.data_mut().get_mut(start..start + usize::from(rows) * row) else {
                return false;
            };
            dest.copy_from_slice(piece.data());
            top += rows;
        }

        // The group's own soft mask and blend mode are on its layer; what the contents set
        // must not apply to the finished pixels a second time.
        self.set_soft_mask(None);
        self.set_blend_mode(BlendMode::Normal);
        // A pattern painted earlier leaves its paint transform on the context.
        self.ctx.set_paint_transform(Affine::IDENTITY);
        self.draw_pixmap(Arc::new(result), ImageQuality::Low, Affine::translate((x0, y0)));
        true
    }

    fn push_transparency_group(
        &mut self,
        opacity: f32,
        mask: Option<SoftMask<'_>>,
        blend_mode: BlendMode,
    ) {
        // PdfCraft patch (22): nothing is layered in a knockout erase pass.
        if self.erasing {
            self.erase_groups += 1;
            return;
        }
        // PdfCraft patch (32): a group composited with a blend mode other than Normal, outside
        // every other group, blends with what is under the tiling cell (see `set_blend_mode`).
        if blend_mode != BlendMode::Normal && self.image_transparency_stack.is_empty() {
            self.cell_blends = true;
        }
        // PdfCraft patch (26): an image or group of another pass than the current one clears
        // what is under its shape instead of painting: its layer, drawn at full opacity with no
        // soft mask, composites with `Compose::DestOut`. That clears the coverage of a masked
        // image's or a stencil's mask too, which `knockout_image` leaves alone.
        let (opacity, mask, layer_blend) = if self.knockout_pass_skips(blend_mode) {
            (1.0, None, peniko::BlendMode::new(Mix::Normal, Compose::DestOut))
        } else {
            (opacity, mask, convert_blend_mode(blend_mode))
        };
        let settings = *self.ctx.render_settings();
        let edges = self.edges.soft_mask();
        let force_images_may_have_transparency = mask.is_some()
            || blend_mode != BlendMode::Normal
            || self
                .image_transparency_stack
                .last()
                .copied()
                .unwrap_or(false);
        self.ctx.push_layer(
            None,
            Some(layer_blend),
            Some(opacity),
            // TODO: Deduplicate
            mask.map(|m| {
                let width = self.ctx.width();
                let height = self.ctx.height();

                self.soft_mask_cache
                    .entry(m.cache_key())
                    .or_insert_with(|| draw_soft_mask(&m, settings, width, height, self.preview, edges, &self.warning_sink))
                    .clone()
            }),
            None,
        );
        self.image_transparency_stack
            .push(force_images_may_have_transparency);
        self.knockout.push(false);
    }

    fn pop_clip_path(&mut self) {
        self.ctx.pop_clip_path();
    }

    fn pop_transparency_group(&mut self) {
        if self.erasing && self.erase_groups > 0 {
            self.erase_groups -= 1;
            return;
        }
        self.image_transparency_stack.pop();
        self.knockout.pop();
        if self.erased_images.last().is_some_and(|erased| erased.depth > self.knockout.len()) {
            self.erased_images.pop();
        }
        self.ctx.pop_layer();
    }

    /// PdfCraft patch (22): the group just pushed is a knockout group. Its elements are drawn
    /// with `Compose::Copy`, which (weighted by coverage) replaces what earlier elements drew
    /// where the element's shape is, so each element composites with the group's initial
    /// backdrop (transparent: an isolated group, and the non-isolated approximation every
    /// group layer here already makes) instead of with the elements before it. Against a
    /// transparent backdrop the element's own blend mode has nothing to blend with, so the
    /// mix is Normal. This covers paths, strokes, glyph outlines and shadings. Images and
    /// nested groups are drawn into a layer of their own, which can't be copied (it covers the
    /// whole canvas, transparent where nothing was drawn): what is under their shape is cleared
    /// first (`knockout_shape`, the knockout erase pass) and the layer composites over it.
    fn set_knockout(&mut self) {
        if let Some(top) = self.knockout.last_mut() {
            *top = true;
            self.ctx.set_blend_mode(knockout_blend_mode());
        }
    }

    /// PdfCraft patch (22): in a knockout group, clear what the group drew under `shape` (a
    /// transparent fill with `Compose::Copy`, weighted by coverage) before an element drawn into
    /// a layer of its own composites there, so the element replaces it.
    fn knockout_erase_wanted(&mut self) -> bool {
        self.in_knockout() && !self.erasing
    }

    fn begin_knockout_erase(&mut self) {
        self.erasing = true;
        self.erase_groups = 0;
        // The interpreter pushes the group's layer right after the erase pass.
        self.erased_images.push(ErasedImages::new(self.knockout.len() + 1));
    }

    fn end_knockout_erase(&mut self) {
        self.erasing = false;
        self.erase_groups = 0;
        self.ctx.set_blend_mode(knockout_blend_mode());
    }

    fn begin_nested_content(&mut self) {
        self.for_nested_images(ErasedImages::begin_nested);
    }

    fn end_nested_content(&mut self) {
        self.for_nested_images(ErasedImages::end_nested);
    }

    fn begin_knockout_pass(&mut self, mode: BlendMode) {
        if self.in_knockout() && !self.erasing {
            self.start_image_pass(mode);
            self.knockout_passes.push(KnockoutPass {
                depth: self.knockout.len(),
                mode,
                element_mode: BlendMode::Normal,
                other_modes: Vec::new(),
            });
        }
    }

    fn end_knockout_pass(&mut self) -> Vec<BlendMode> {
        // In an erase pass `begin_knockout_pass` started nothing; the pass at this depth belongs
        // to the knockout group being erased into, and stays.
        if self.erasing {
            return Vec::new();
        }
        let depth = self.knockout.len();
        match self.knockout_passes.last() {
            Some(pass) if pass.depth == depth => {
                let other_modes = self.knockout_passes.pop().map(|pass| pass.other_modes).unwrap_or_default();
                self.end_image_pass(depth, other_modes.len());
                other_modes
            }
            _ => Vec::new(),
        }
    }

    fn in_knockout_group(&mut self) -> bool {
        self.in_knockout()
    }

    fn knockout_image(&mut self, image: &hayro_interpret::RasterImage<'_>, transform: Affine) {
        // An ink pass draws no image: `draw_image` ends it, and its group is drawn without passes.
        if !self.in_knockout() || self.ink.pass.is_some() {
            return;
        }
        // Only an image `draw_image` will draw. Craft patch (skipped images): it is prepared here
        // and `draw_image` draws what was prepared, so an image past the renderer's limits, or
        // whose buffers can't be allocated, clears nothing.
        let Some(size) = self.image_draw_size(image.width(), image.height(), transform) else {
            return;
        };
        let mut prepared = self.prepare_drawn_raster(image, transform, size);
        if let Some(prepared) = &prepared {
            // The rectangle and edges the image is drawn with, so a pixel it doesn't paint, such as
            // one it was snapped away from, isn't cleared. A glyph's image fades into a transparent
            // frame instead: its frame isn't cleared, and its edges are cleared as a path's are.
            let (frame, threshold) = if self.in_type3_glyph {
                (f64::from(GLYPH_IMAGE_FRAME), self.edges.threshold)
            } else {
                (0.0, IMAGE_ALIASING_THRESHOLD)
            };
            let (width, height) = (prepared.pixels.width(), prepared.pixels.height());
            let pixels = Rect::new(0.0, 0.0, f64::from(width), f64::from(height)).inflate(-frame, -frame);
            let shape = prepared.transform * pixels.to_path(0.1);
            self.ctx.set_aliasing_threshold(threshold);
            self.knockout_shape(&shape);
            self.ctx.set_aliasing_threshold(self.edges.threshold);
        }
        if self.erasing {
            self.record_erased_image(image_placement(image, transform), prepared.as_mut());
        }
        self.prepared_image = Some(prepared);
    }

    fn knockout_shape(&mut self, shape: &BezPath) {
        if !self.in_knockout() {
            return;
        }
        let old_transform = *self.ctx.transform();
        let old_rule = *self.ctx.fill_rule();
        self.ctx.set_transform(Affine::IDENTITY);
        self.ctx.set_fill_rule(Fill::NonZero);
        self.ctx.set_blend_mode(knockout_blend_mode());
        self.ctx.set_paint(AlphaColor::<Srgb>::new([0.0, 0.0, 0.0, 0.0]));
        self.ctx.fill_path(shape);
        self.ctx.set_fill_rule(old_rule);
        self.ctx.set_transform(old_transform);
    }

    fn set_soft_mask(&mut self, mask: Option<SoftMask<'_>>) {
        let settings = *self.ctx.render_settings();
        let edges = self.edges.soft_mask();
        self.cur_mask = mask.map(|m| {
            let width = self.ctx.width();
            let height = self.ctx.height();

            self.soft_mask_cache
                .entry(m.cache_key())
                .or_insert_with(|| draw_soft_mask(&m, settings, width, height, self.preview, edges, &self.warning_sink))
                .clone()
        });
        if let Some(mask) = self.cur_mask.clone() {
            self.ctx.set_mask(mask);
        } else {
            self.ctx.reset_mask();
        }
    }

    fn draw_path(
        &mut self,
        path: &BezPath,
        transform: Affine,
        paint: &Paint<'_>,
        draw_mode: &PathDrawMode,
    ) {
        // PdfCraft patch (34): counted for `paths_drawn`.
        let _ = PATHS_DRAWN.try_with(|n| n.set(n.get().saturating_add(1)));
        match draw_mode {
            PathDrawMode::Fill(f) => {
                Self::fill_path(self, path, transform, paint, *f, false);
            }
            PathDrawMode::Stroke(s) => {
                Self::stroke_path(self, path, transform, paint, s, false);
            }
        }
    }

    /// PdfCraft patch (17): the reading-colours mapping is suspended for annotations.
    fn begin_annotations(&mut self) {
        self.in_annotations = true;
    }

    /// PdfCraft patch (17): back to document content; reading colours apply again.
    fn end_annotations(&mut self) {
        self.in_annotations = false;
    }

    fn draw_rect(
        &mut self,
        rect: &Rect,
        transform: Affine,
        paint: &Paint<'_>,
        draw_mode: &PathDrawMode,
    ) {
        let path = rect.to_path(0.1);
        match draw_mode {
            PathDrawMode::Fill(fill_rule) => {
                self.ctx.set_fill_rule(convert_fill_rule(*fill_rule));
                self.ctx.set_transform(transform);
                // PdfCraft patch: see `may_paint_canvas`.
                if !may_paint_canvas(&path, transform, 0.0, self.ctx.width(), self.ctx.height()) {
                    return;
                }

                // PdfCraft patch: apply the reading-colours mapping before painting.
                let paint = self.replaced(paint, false);
                let PaintSetup::Clip(clip_path) = self.set_paint(&paint, &path, false) else { return };
                // PdfCraft patch (32): a tiling cell that blends is drawn over the backdrop.
                if self.backdrop_tiles && self.draw_tiles_on_backdrop(&paint, &path, transform, *fill_rule, false) {
                    return;
                }
                if let Some(clip_path) = clip_path.as_ref() {
                    self.push_clip_path_inner(clip_path, *fill_rule);
                }

                self.ctx.fill_rect(rect);

                if clip_path.is_some() {
                    self.ctx.pop_clip_path();
                }
            }
            PathDrawMode::Stroke(s) => {
                Self::stroke_path(self, &path, transform, paint, s, false);
            }
        }
    }

    fn draw_glyph(
        &mut self,
        glyph: &Glyph<'a>,
        transform: Affine,
        glyph_transform: Affine,
        paint: &Paint<'a>,
        draw_mode: &GlyphDrawMode,
    ) {
        // Craft patch (skipped images): the page's budget can refuse a Type 3 glyph, as it can a form.
        let nested = matches!(glyph, Glyph::Type3(_));
        if nested {
            self.begin_nested_content();
        }
        match draw_mode {
            GlyphDrawMode::Fill => {
                Self::fill_glyph(self, glyph, transform, glyph_transform, paint);
            }
            GlyphDrawMode::Stroke(s) => {
                Self::stroke_glyph(self, glyph, transform, glyph_transform, paint, s);
            }
            GlyphDrawMode::Invisible | GlyphDrawMode::Clip => {
                // PdfCraft patch: neither mode paints; clipping was installed by the interpreter.
            }
        }
        if nested {
            self.end_nested_content();
        }
    }

    fn set_blend_mode(&mut self, blend_mode: BlendMode) {
        // PdfCraft patch (32): outside every group, a blend mode other than Normal blends with
        // what is under the tiling cell this renderer may be drawing.
        if blend_mode != BlendMode::Normal && self.image_transparency_stack.is_empty() {
            self.cell_blends = true;
        }
        // PdfCraft patch (26): the blend mode of the element about to paint, for its pass (an
        // erase pass paints nothing, and its content's modes are not the element's).
        if !self.erasing
            && let Some(pass) = self.knockout_pass()
        {
            pass.element_mode = blend_mode;
        }
        // PdfCraft patch (22): inside a knockout group every element replaces what it covers.
        let mode = if self.in_knockout() {
            knockout_blend_mode()
        } else {
            convert_blend_mode(blend_mode)
        };
        self.ctx.set_blend_mode(mode);
    }
}

/// PdfCraft patch (32): the most tiles a fill or stroke draws its tiling cell in, over the
/// backdrop, when the cell blends (see `Renderer::draw_tiles_on_backdrop`); each one interprets
/// the cell's content again. A shape reaching more tiles takes the cell pixmap, as if the cell
/// were an isolated group.
const MAX_BACKDROP_TILES: u32 = 256;

/// PdfCraft patch (32): the most tiles one page draws over the backdrop, counted across every
/// fill and stroke and every nesting level (a blending cell drawn inside another one's tile, or
/// inside a cell pixmap, draws from the same allowance). Each tile interprets its cell again,
/// rasterizing any pattern inside it, so the per-shape [`MAX_BACKDROP_TILES`] alone doesn't bound
/// the page. A shape needing more tiles than are left takes the cell pixmap; a later one that
/// fits what is left still draws from it.
const MAX_PAGE_BACKDROP_TILES: u32 = 4096;

/// PdfCraft patch (32): the largest tile index drawn over the backdrop: integers up to here are
/// exact in `f64`, and well inside `i64`.
const MAX_TILE_INDEX: f64 = 4_503_599_627_370_496.0; // 2^52

thread_local! {
    /// PdfCraft patch (32): what is left of [`MAX_PAGE_BACKDROP_TILES`] on this thread (a page
    /// renders on one thread; [`reset_backdrop_tiles`] refills it for each one).
    static BACKDROP_TILES_LEFT: std::cell::Cell<u32> = const { std::cell::Cell::new(MAX_PAGE_BACKDROP_TILES) };
}

/// PdfCraft patch (32): refill the page's allowance of tiles drawn over the backdrop.
pub(crate) fn reset_backdrop_tiles() {
    BACKDROP_TILES_LEFT.with(|left| left.set(MAX_PAGE_BACKDROP_TILES));
}

/// PdfCraft patch (32): take `tiles` from the page's allowance; `false`, taking nothing, when
/// fewer are left.
fn take_backdrop_tiles(tiles: u32) -> bool {
    BACKDROP_TILES_LEFT.with(|left| match left.get().checked_sub(tiles) {
        Some(rest) => {
            left.set(rest);
            true
        }
        None => false,
    })
}

/// PdfCraft patch (backport of hayro 0.8): largest per-channel error allowed when approximating
/// a shading function by gradient stops.
const NATIVE_GRADIENT_TOLERANCE: f32 = 0.01;

/// PdfCraft patch (backport of hayro 0.8): a `vello_cpu` gradient for an approximated shading.
fn native_gradient(native: hayro_interpret::gradient::SvgGradient) -> PaintType {
    use hayro_interpret::gradient::SvgGradientKind;

    let stops = native
        .stops
        .iter()
        .map(|stop| ColorStop {
            offset: stop.offset,
            color: DynamicColor::from_alpha_color(AlphaColor::<Srgb>::new(stop.color)),
        })
        .collect::<Vec<_>>();

    match native.kind {
        SvgGradientKind::Linear { start, end } => Gradient::new_linear(start, end),
        SvgGradientKind::Radial {
            start_center,
            start_radius,
            end_center,
            end_radius,
        } => Gradient::new_two_point_radial(start_center, start_radius, end_center, end_radius),
    }
    .with_extend(peniko::Extend::Pad)
    .with_stops(stops.as_slice())
    .into()
}

// TODO: Deduplicate with hayro-svg?
fn render_shading_texture(
    path_bbox: Rect,
    shading_pattern: &EncodedShadingPattern,
) -> (Vec<PremulRgba8>, u32, u32, Affine, bool) {
    let base_width = (path_bbox.width() as f32).max(1.0);
    let base_height = (path_bbox.height() as f32).max(1.0);

    let width = (base_width).ceil() as u32;
    let height = (base_height).ceil() as u32;

    let (x_advance, y_advance) = x_y_advances(&shading_pattern.base_transform);

    let mut buf = vec![PremulRgba8::from_u32(0); width as usize * height as usize];
    let mut start_point = shading_pattern.base_transform
        * Affine::translate((0.5, 0.5))
        * Point::new(path_bbox.x0, path_bbox.y0);
    let mut may_have_transparency = false;

    for row in buf.chunks_exact_mut(width as usize) {
        let mut point = start_point;

        for pixel in row {
            let sample = shading_pattern.sample(point);
            *pixel = AlphaColor::<Srgb>::new(sample).premultiply().to_rgba8();
            may_have_transparency |= pixel.a != 255;

            point += x_advance;
        }

        start_point += y_advance;
    }

    (
        buf,
        width,
        height,
        Affine::translate((path_bbox.x0, path_bbox.y0)),
        may_have_transparency,
    )
}

fn soft_mask_renderer(
    settings: &RenderSettings,
    width: u16,
    height: u16,
    preview: bool,
    edges: Edges,
    warning_sink: &WarningSinkFn,
) -> Renderer {
    Renderer {
        ctx: budgeted_context(width, height, derive_settings(settings)),
        // PdfCraft patch: a soft mask must keep its original luminance values, so its
        // content is never remapped by the reading-colours setting.
        color_replacement: None,
        in_annotations: false,
        knockout: Vec::new(),
        erasing: false,
        knockout_passes: Vec::new(),
        erase_groups: 0,
        prepared_image: None,
        erased_images: Vec::new(),
        pass_images: None,
        logged_kept_images: HashSet::new(),
        inside_pattern: false,
        cur_mask: None,
        soft_mask_cache: HashMap::default(),
        tiling_cells: TilingCells::default(),
        outline_cache: Rc::new(std::cell::RefCell::new(HashMap::new())),
        in_type3_glyph: false,
        in_soft_mask: true,
        scaler: Scaler::new(ResamplingFunction::CatmullRom),
        preview,
        image_transparency_stack: Vec::new(),
        ink: InkState::default(),
        cell_blends: false,
        backdrop_tiles: false,
        // Craft patch (hard edges): a soft mask keeps anti-aliased edges, and the page's
        // thinnest-stroke floor (see `Edges::soft_mask`).
        edges,
        warning_sink: warning_sink.clone(),
    }
}

fn draw_soft_mask(
    mask: &SoftMask<'_>,
    settings: RenderSettings,
    width: u16,
    height: u16,
    preview: bool,
    edges: Edges,
    warning_sink: &WarningSinkFn,
) -> Mask {
    let mut rendered_mask = if mask.mask_type() == MaskType::Luminosity && mask.is_device_cmyk() {
        cmyk_luminosity(mask, &settings, width, height, preview, edges, warning_sink)
    } else {
        let mut renderer = soft_mask_renderer(&settings, width, height, preview, edges, warning_sink);

        let bg_color = mask.background_color().to_rgba();
        let apply_bg = bg_color.to_rgba8() != BLACK.to_rgba8().to_u8_array();

        if apply_bg {
            renderer
                .ctx
                .set_paint(AlphaColor::<Srgb>::new(bg_color.components()));
            renderer
                .ctx
                .fill_rect(&Rect::new(0.0, 0.0, width as f64, height as f64));
            renderer.ctx.push_layer(None, None, None, None, None);
        }

        mask.interpret(&mut renderer);

        if apply_bg {
            renderer.ctx.pop_layer();
        }

        let mut pix = offscreen_pixmap(width, height, false);
        renderer.ctx.flush();
        let mut resources = vello_cpu::Resources::default();
        renderer.ctx.render_to_pixmap(&mut resources, &mut pix);

        match mask.mask_type() {
            MaskType::Luminosity => Mask::new_luminance(&pix),
            MaskType::Alpha => Mask::new_alpha(&pix),
        }
    };

    if let Some(transfer_function) = mask.transfer_function() {
        let mut map = Vec::new();

        for y in 0..rendered_mask.height() {
            for x in 0..rendered_mask.width() {
                map.push(
                    (transfer_function.apply(rendered_mask.sample(x, y) as f32 / 255.0) * 255.0
                        + 0.5) as u8,
                );
            }
        }

        rendered_mask = Mask::from_parts(map, rendered_mask.width(), rendered_mask.height());
    }

    rendered_mask
}

/// Craft patch (CMYK masks): a luminosity mask whose group is DeviceCMYK. ISO 32000-2 §11.6.5.2
/// takes the luminosity of the group's CMYK result, which §10.4.2.2 defines as `1 - min(1, 0.3c
/// + 0.59m + 0.11y + k)`. Taken from the colors as drawn, through the CMYK profile, K 100%
/// would leave about a tenth of the masked object visible. So each process ink's plate of the
/// group is drawn over the backdrop's film, and the formula is applied to the four tints.
fn cmyk_luminosity(
    mask: &SoftMask<'_>,
    settings: &RenderSettings,
    width: u16,
    height: u16,
    preview: bool,
    edges: Edges,
    warning_sink: &WarningSinkFn,
) -> Mask {
    let backdrop = mask.background_color();
    let pixels = usize::from(width) * usize::from(height);
    let mut ink = vec![0.0_f32; pixels];
    for (plate_ink, weight) in hayro_interpret::color::Ink::PROCESS.into_iter().zip([0.3, 0.59, 0.11, 1.0]) {
        let plate = mask.plate(plate_ink);
        let film = 1.0 - plate.tint(&backdrop);
        let mut renderer = soft_mask_renderer(settings, width, height, preview, edges, warning_sink);
        renderer.ctx.set_paint(AlphaColor::<Srgb>::new([film, film, film, 1.0]));
        renderer
            .ctx
            .fill_rect(&Rect::new(0.0, 0.0, width as f64, height as f64));
        renderer.ctx.push_layer(None, None, None, None, None);
        mask.interpret_plate(&mut renderer, plate);
        renderer.ctx.pop_layer();

        let mut pix = offscreen_pixmap(width, height, false);
        renderer.ctx.flush();
        let mut resources = vello_cpu::Resources::default();
        renderer.ctx.render_to_pixmap(&mut resources, &mut pix);
        // The backdrop is opaque, so every pixel is too: red is the film.
        for (sum, px) in ink.iter_mut().zip(pix.data()) {
            *sum += weight * (1.0 - f32::from(px.r) / 255.0);
        }
    }
    let values = ink
        .into_iter()
        .map(|sum| ((1.0 - sum.min(1.0)) * 255.0 + 0.5) as u8)
        .collect();
    Mask::from_parts(values, width, height)
}

pub(crate) fn max_factor(transform: &Affine) -> f32 {
    let scale_skew_transform = {
        let c = transform.as_coeffs();
        Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0])
    };

    let x_advance = scale_skew_transform * Point::new(1.0, 0.0);
    let y_advance = scale_skew_transform * Point::new(0.0, 1.0);

    x_advance
        .to_vec2()
        .length()
        .max(y_advance.to_vec2().length()) as f32
}

pub(crate) fn x_y_advances(transform: &Affine) -> (Vec2, Vec2) {
    let scale_skew_transform = {
        let c = transform.as_coeffs();
        Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0])
    };

    let x_advance = scale_skew_transform * Point::new(1.0, 0.0);
    let y_advance = scale_skew_transform * Point::new(0.0, 1.0);

    (
        Vec2::new(x_advance.x, x_advance.y),
        Vec2::new(y_advance.x, y_advance.y),
    )
}

fn convert_fill_rule(fill_rule: FillRule) -> Fill {
    match fill_rule {
        FillRule::NonZero => Fill::NonZero,
        FillRule::EvenOdd => Fill::EvenOdd,
    }
}

/// PdfCraft patch (26): one blend-mode pass over a knockout group (`Device::begin_knockout_pass`).
struct KnockoutPass {
    /// `knockout.len()` with the group pushed: its own elements are drawn at this depth.
    depth: usize,
    /// The blend mode whose elements paint in this pass.
    mode: BlendMode,
    /// The blend mode of the element painting now (`set_blend_mode`).
    element_mode: BlendMode,
    /// The other blend modes this pass's elements used, each once (at most one per mode).
    other_modes: Vec<BlendMode>,
}

/// PdfCraft patch (79): applies a tiling pattern's fill or stroke opacity (`ca`/`CA` when it is
/// painted, ISO 32000-2 §11.6.4.4) to its rendered cell. vello_cpu 0.0.8 can't take it as the
/// image sampler's alpha (`encode_into` refuses anything but 1), so the premultiplied pixels are
/// scaled. A cell was drawn at full opacity whatever `ca` said. An opacity that is not a number
/// leaves the cell as it is; one outside 0–1 is clamped, as for a solid colour.
fn apply_tiling_opacity(pix: &mut Pixmap, opacity: f32) {
    if opacity.is_nan() {
        return;
    }
    // In 0..=255 after the clamp, so the cast is exact.
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    if alpha != u8::MAX {
        pix.multiply_alpha(alpha);
    }
}

/// PdfCraft patch (26): `paint` at full opacity, for the shape it covers.
fn shape_of<'a>(paint: &Paint<'a>) -> Paint<'a> {
    match paint {
        Paint::Pattern(p) => match p.as_ref() {
            Pattern::Shading(s) => {
                let mut s = s.clone();
                s.opacity = 1.0;
                Paint::Pattern(Box::new(Pattern::Shading(s)))
            }
            // PdfCraft patch (79): a tiling pattern's paint-time opacity too.
            Pattern::Tiling(t) => {
                let mut t = t.clone();
                t.opacity = 1.0;
                Paint::Pattern(Box::new(Pattern::Tiling(t)))
            }
        },
        Paint::Color(_) => paint.clone(),
    }
}

/// PdfCraft patch (26): whether `paint` is a shading.
fn is_shading(paint: &Paint<'_>) -> bool {
    matches!(paint, Paint::Pattern(p) if matches!(p.as_ref(), Pattern::Shading(_)))
}

/// PdfCraft patch (22): how an element of a knockout group is drawn (see `set_knockout`).
fn knockout_blend_mode() -> peniko::BlendMode {
    peniko::BlendMode::new(Mix::Normal, Compose::Copy)
}

/// PdfCraft patch (19): the part of `bbox` a shading encoded within it paints. A mesh paints
/// only around its triangles, and nothing (`None`) when none is in `bbox`; its empty extent is
/// `Rect::ZERO`, at the canvas origin, so it is tested before intersecting, or a 1 × 1
/// transparent texture would still be painted over the whole path (310 of them cost 230 ms per
/// tile). Any other shading paints all of `bbox`.
fn mesh_area(bbox: Rect, encoded: &EncodedShadingPattern) -> Option<Rect> {
    let Some(extent) = encoded.extent else {
        return Some(bbox);
    };
    if extent.width() <= 0.0 || extent.height() <= 0.0 {
        return None;
    }
    let area = bbox.intersect(extent.inflate(1.0, 1.0));
    (area.width() > 0.0 && area.height() > 0.0).then_some(area)
}

fn convert_blend_mode(blend_mode: BlendMode) -> peniko::BlendMode {
    let mix = match blend_mode {
        BlendMode::Normal => Mix::Normal,
        BlendMode::Multiply => Mix::Multiply,
        BlendMode::Screen => Mix::Screen,
        BlendMode::Overlay => Mix::Overlay,
        BlendMode::Darken => Mix::Darken,
        BlendMode::Lighten => Mix::Lighten,
        BlendMode::ColorDodge => Mix::ColorDodge,
        BlendMode::ColorBurn => Mix::ColorBurn,
        BlendMode::HardLight => Mix::HardLight,
        BlendMode::SoftLight => Mix::SoftLight,
        BlendMode::Difference => Mix::Difference,
        BlendMode::Exclusion => Mix::Exclusion,
        BlendMode::Hue => Mix::Hue,
        BlendMode::Saturation => Mix::Saturation,
        BlendMode::Color => Mix::Color,
        BlendMode::Luminosity => Mix::Luminosity,
    };

    peniko::BlendMode::new(mix, Compose::SrcOver)
}

/// PdfCraft patch: how far a stroke's paint reaches past its path, in user units: half the width
/// times the larger of the miter limit and √2 (a miter join or a square cap). A miter limit that
/// isn't finite leaves miters unbounded, so the reach is too.
fn stroke_reach(stroke: &kurbo::Stroke) -> f64 {
    let miter = stroke.miter_limit.abs();
    stroke.width / 2.0
        * if miter.is_finite() {
            miter.max(std::f64::consts::SQRT_2)
        } else {
            f64::INFINITY
        }
}

/// PdfCraft patch (20): whether a cell's scale can draw it at full size: finite and positive. A
/// `/BBox` too thin to divide by (1e-40 wide passes the zero-area check) gives an infinite scale,
/// which would send non-finite geometry to the cell renderer; such a cell keeps the old path.
pub fn usable_cell_scale(xs: f32, ys: f32) -> bool {
    xs.is_finite() && ys.is_finite() && xs > 0.0 && ys > 0.0
}

/// PdfCraft patch (20): whether `path` (drawn with `path_transform`, its paint reaching `reach`
/// device pixels past it), mapped into the space of a tiling pattern with matrix `matrix`, can
/// only meet the first cell's `/BBox`: every other cell's content lies a whole step or more
/// away. False when the matrix can't be inverted or the bounds aren't finite.
pub(crate) fn shows_one_cell(matrix: &Affine, path_transform: &Affine, path: &BezPath, reach: f64, bbox: Rect, x_step: f32, y_step: f32) -> bool {
    if matrix.determinant().abs() < 1e-12 || !matrix.determinant().is_finite() {
        return false;
    }
    let device = (*path_transform * path.clone()).bounding_box().inflate(reach, reach);
    let bounds = (matrix.inverse() * device.to_path(0.1)).bounding_box();
    let (sx, sy) = (f64::from(x_step.abs()), f64::from(y_step.abs()));
    let finite = [bounds.x0, bounds.y0, bounds.x1, bounds.y1, sx, sy].iter().all(|v| v.is_finite());
    // Cell k's content spans `bbox + k × step`; with k = ±1 out of reach, so is every other.
    finite
        && bounds.x1 < bbox.x0 + sx
        && bounds.x0 > bbox.x1 - sx
        && bounds.y1 < bbox.y0 + sy
        && bounds.y0 > bbox.y1 - sy
}

/// PdfCraft patch: the scale for a tiling cell, lowered so that the cell pixmap (`|step| ×
/// scale` pixels a side) stays within `max_pixels`. Geometry is unchanged (the pattern transform
/// is derived from the scale); an over-large step only renders at lower resolution.
pub fn tiling_cell_scale(scale: f32, step: f32, max_pixels: f32) -> f32 {
    let step = step.abs();
    if step.is_finite() && step > 0.0 && scale * step > max_pixels {
        max_pixels / step
    } else {
        scale
    }
}

/// PdfCraft patch (25): the side of a tiling cell pixmap in pixels, and the scale to draw the
/// cell at so that one `step` spans exactly that many pixels. The pixmap repeats every whole
/// number of pixels; drawing the cell at `scale` itself would repeat it at `round(scale × step)`
/// instead of `scale × step`, a fraction of a pixel off at every step (ISO 32000-2 8.7.3.1: cells
/// are displaced by multiples of `/XStep` and `/YStep`). The side is kept within 1 and
/// `max_pixels` (itself at most `u16::MAX`). When `scale × step` isn't finite and positive,
/// `scale` is kept and the side is `max_pixels` for an infinite product, 1 otherwise.
pub fn tiling_cell_pixels(scale: f32, step: f32, max_pixels: f32) -> (u16, f64) {
    // A whole number of pixels; `max` and `min` (not `clamp`, which panics on NaN) make a NaN cap 1.
    let max = f64::from(max_pixels).floor().max(1.0).min(f64::from(u16::MAX));
    let (scale, step) = (f64::from(scale), f64::from(step.abs()));
    let exact = scale * step;
    if !(exact.is_finite() && exact > 0.0) {
        let pixels = if exact == f64::INFINITY { max } else { 1.0 };
        // In 1..=u16::MAX, so the cast is exact.
        return (pixels as u16, scale);
    }
    let pixels = exact.round().max(1.0).min(max);
    // `pixels` is in 1..=u16::MAX, so the cast is exact; `step` is positive and finite here
    // (`exact` is), so the division is too.
    (pixels as u16, pixels / step)
}

#[cfg(test)]
mod snap_tests {
    use super::{snap_minified_image, Affine};

    /// The skew a snap drops is measured as the distance it moves the image's far edge, not as a
    /// coefficient against the scale: a 40 000 sample wide image skewed by 4e-5 per sample moves
    /// its far edge 1.6 device pixels, and must keep its full transform (#5640 review).
    #[test]
    fn a_skew_that_moves_a_far_edge_is_not_snapped() {
        let source = (40_000, 400);
        let planned = (20_000, 200);
        // Upright, shrunk to half, sheared so the far end sits 1.6 pixels lower: not snapped.
        let skewed = Affine::new([0.5, 4e-5, 0.0, 0.5, 0.3, 0.3]);
        assert!(snap_minified_image(&skewed, source, planned).is_none());
        // A quarter turn with the same stray term along device x: not snapped either.
        let turned = Affine::new([4e-5, 0.5, -0.5, 0.0, 200.3, 0.3]);
        assert!(snap_minified_image(&turned, source, (20_000, 200)).is_none());
        // Rounding noise far below a hundredth of a pixel at the far edge still snaps.
        let noisy = Affine::new([0.5, 1e-9, 0.0, 0.5, 0.3, 0.3]);
        assert!(snap_minified_image(&noisy, source, planned).is_some());
        let turned_noisy = Affine::new([1e-9, 0.5, -0.5, 0.0, 200.3, 0.3]);
        assert!(snap_minified_image(&turned_noisy, source, (20_000, 200)).is_some());
    }
}

/// PdfCraft patch: the area-averaging shrink of non-interpolated images.
#[cfg(test)]
mod area_shrink_tests {
    use super::{
        AREA_ONE, AreaAxis, ImageData, LumaData, MAX_IMAGE_PIXELS, RgbData, area_shrink,
        area_shrink_premultiplied, area_taps, mask_on_image_grid, premultiply_rgba,
    };

    /// Deterministic samples that vary from one to the next.
    fn noise(len: usize, seed: u32) -> Vec<u8> {
        let mut x = seed.wrapping_mul(2_654_435_761) | 1;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x >> 24) as u8
            })
            .collect()
    }

    /// The shrink as two whole passes, every row averaged down and then every row across, each
    /// rounded to a byte: what `area_shrink` did before it worked a row at a time.
    fn two_pass_shrink<const N: usize>(data: &[u8], (sw, sh): (u32, u32), (tw, th): (u32, u32)) -> Vec<u8> {
        let round = |acc: u64| ((acc + AREA_ONE / 2) >> 16).min(255) as u8;
        let row_len = sw as usize * N;
        let tall: Vec<u8> = (0..th)
            .flat_map(|t| {
                (0..row_len).map(move |i| {
                    round(area_taps(sh, th, t).map(|(s, w)| w * u64::from(data[s * row_len + i])).sum())
                })
            })
            .collect();
        tall.chunks_exact(row_len)
            .flat_map(|row| {
                (0..tw).flat_map(move |t| {
                    (0..N).map(move |c| round(area_taps(sw, tw, t).map(|(s, w)| w * u64::from(row[s * N + c])).sum()))
                })
            })
            .collect()
    }

    /// Working a row at a time gives the same bytes as two whole passes, in both directions, one
    /// direction alone, and with source rows shared by neighbouring targets.
    #[test]
    fn a_row_at_a_time_shrink_equals_two_whole_passes() {
        let sizes = [((7, 5), (3, 2)), ((10, 3), (6, 3)), ((4, 9), (4, 4)), ((13, 11), (1, 1)), ((31, 17), (12, 7))];
        for (i, (source, target)) in sizes.into_iter().enumerate() {
            let gray = noise((source.0 * source.1) as usize, i as u32);
            assert_eq!(area_shrink::<1>(&gray, source, target), Some(two_pass_shrink::<1>(&gray, source, target)), "{source:?} → {target:?}");
            let rgba = noise((source.0 * source.1 * 4) as usize, i as u32 + 99);
            assert_eq!(area_shrink::<4>(&rgba, source, target), Some(two_pass_shrink::<4>(&rgba, source, target)), "{source:?} → {target:?}");
        }
    }

    /// Premultiplying a row at a time as it is averaged gives the same bytes as premultiplying the
    /// whole expanded RGBA first and shrinking that, for gray and RGB colour.
    #[test]
    fn premultiplying_row_by_row_equals_premultiplying_the_whole_image() {
        let sizes = [((7, 5), (3, 2)), ((10, 3), (6, 3)), ((4, 9), (4, 4)), ((31, 17), (12, 7))];
        for (i, (source, target)) in sizes.into_iter().enumerate() {
            let (w, h) = source;
            let pixels = (w * h) as usize;
            let alpha = noise(pixels, i as u32 + 7);
            let gray = noise(pixels, i as u32 + 11);
            let rgb = noise(pixels * 3, i as u32 + 13);
            let colors = [
                ImageData::Luma(LumaData { data: gray.clone(), width: w, height: h, interpolate: false, one_bit: false, scale_factors: (1.0, 1.0) }),
                ImageData::Rgb(RgbData { data: rgb.clone(), width: w, height: h, interpolate: false, one_bit: false, scale_factors: (1.0, 1.0) }),
            ];
            for color in &colors {
                let mut whole: Vec<u8> = match color {
                    ImageData::Luma(_) => gray.iter().zip(&alpha).flat_map(|(g, a)| [*g, *g, *g, *a]).collect(),
                    ImageData::Rgb(_) => rgb.chunks_exact(3).zip(&alpha).flat_map(|(c, a)| [c[0], c[1], c[2], *a]).collect(),
                };
                premultiply_rgba(&mut whole);
                assert_eq!(
                    area_shrink_premultiplied(color, &alpha, source, target),
                    area_shrink::<4>(&whole, source, target),
                    "{source:?} → {target:?}"
                );
            }
            let short = alpha.get(1..).unwrap_or_default();
            assert_eq!(area_shrink_premultiplied(&colors[0], short, source, target), None, "alpha shorter than the image");
        }
    }

    fn mask(data: &[u8], width: u32, height: u32) -> LumaData {
        LumaData { data: data.to_vec(), width, height, interpolate: false, one_bit: false, scale_factors: (1.0, 1.0) }
    }

    /// Each image sample takes the mask sample under its centre, at whole and fractional ratios.
    #[test]
    fn a_mask_is_sampled_onto_the_image_grid() {
        assert_eq!(mask_on_image_grid(&mask(&[10, 20], 2, 1), 4, 2), Some(vec![10, 10, 20, 20, 10, 10, 20, 20]));
        // Centres of 7 samples over 3: 0.5/7·3 = 0.21 → 0, 1.5/7·3 = 0.64 → 0, 2.5/7·3 = 1.07 → 1, …
        assert_eq!(mask_on_image_grid(&mask(&[1, 2, 3], 3, 1), 7, 1), Some(vec![1, 1, 2, 2, 2, 3, 3]));
    }

    /// A mask that asks for `/Interpolate` is blended between the samples around each centre,
    /// and held at its ends: the centres of 4 samples over 2 lie at -¼, ¼, ¾ and 1¼.
    #[test]
    fn an_interpolated_mask_is_blended_onto_the_image_grid() {
        let smooth = |data: &[u8], width, height| LumaData { interpolate: true, ..mask(data, width, height) };
        assert_eq!(mask_on_image_grid(&smooth(&[0, 255], 2, 1), 4, 2), Some(vec![0, 64, 191, 255, 0, 64, 191, 255]));
        // Centres of 7 samples over 3 lie 3/7 apart, from -2/7 to 2 2/7: a ramp, flat at the ends.
        assert_eq!(mask_on_image_grid(&smooth(&[0, 70, 140], 3, 1), 7, 1), Some(vec![0, 10, 40, 70, 100, 130, 140]));
        assert_eq!(mask_on_image_grid(&smooth(&[0, 255], 1, 2), 1, 4), Some(vec![0, 64, 191, 255]));
        assert_eq!(mask_on_image_grid(&smooth(&[7, 9], 2, 1), 2, 1), Some(vec![7, 9]), "same size is unchanged");
    }

    #[test]
    fn malformed_masks_are_not_sampled() {
        assert_eq!(mask_on_image_grid(&mask(&[], 0, 1), 4, 1), None, "an empty mask");
        assert_eq!(mask_on_image_grid(&mask(&[1, 2], 2, 1), 0, 1), None, "an empty image");
        assert_eq!(mask_on_image_grid(&mask(&[1], 2, 1), 4, 1), None, "mask data shorter than its size");
        assert_eq!(mask_on_image_grid(&mask(&[1, 2, 3, 4], 1, 4), 1, 2), None, "a mask larger than the image");
    }

    /// Every target sample's weights add up to exactly one, and together the targets take every
    /// source sample exactly once (each `dst / src` of it, in fixed point within rounding).
    #[test]
    fn taps_are_exact_partitions_of_unity() {
        for src in 1..=40_u32 {
            for dst in 1..=src {
                let mut taken = vec![0_u64; src as usize];
                for t in 0..dst {
                    let taps: Vec<_> = area_taps(src, dst, t).collect();
                    assert_eq!(taps.iter().map(|(_, w)| w).sum::<u64>(), AREA_ONE, "{src} → {dst}, target {t}");
                    assert!(taps.iter().all(|(_, w)| *w > 0), "{src} → {dst}, target {t}: an empty tap");
                    for (s, w) in taps {
                        taken[s] += w;
                    }
                }
                // Source s is dst/src of one target in all; scaled by src/dst, that is one.
                for (s, w) in taken.iter().enumerate() {
                    let share = (*w * u64::from(src)) as f64 / (AREA_ONE * u64::from(dst)) as f64;
                    assert!((share - 1.0).abs() < 1e-3, "{src} → {dst}: source {s} weighs {share}");
                }
            }
        }
    }

    /// The table the horizontal pass reads holds exactly the taps of every target, in order.
    #[test]
    fn the_tap_table_holds_every_targets_taps() {
        for src in 1..=40_u32 {
            for dst in 1..=src {
                let axis = AreaAxis::new(src, dst).expect("table");
                for t in 0..dst {
                    let (first, weights) = axis.get(t as usize).expect("target");
                    let expected: Vec<(usize, u64)> = area_taps(src, dst, t).collect();
                    let got: Vec<(usize, u64)> = weights.iter().enumerate().map(|(k, w)| (first + k, u64::from(*w))).collect();
                    assert_eq!(got, expected, "{src} → {dst}, target {t}");
                }
                assert_eq!(axis.get(dst as usize), None, "{src} → {dst}: no target past the last");
            }
        }
    }

    /// The largest side an image may have still computes in u64 without overflowing.
    #[test]
    fn taps_at_the_pixel_limit_do_not_overflow() {
        let side = MAX_IMAGE_PIXELS as u32;
        for (dst, t) in [(1, 0), (3, 2), (side - 1, side - 2), (side, side - 1)] {
            assert_eq!(area_taps(side, dst, t).map(|(_, w)| w).sum::<u64>(), AREA_ONE, "{side} → {dst}, target {t}");
        }
    }

    #[test]
    fn flat_images_keep_their_exact_value() {
        for (source, target) in [((7, 5), (3, 2)), ((10, 3), (6, 3)), ((4, 9), (4, 4)), ((13, 11), (1, 1))] {
            let data = vec![77_u8; (source.0 * source.1 * 3) as usize];
            let out = area_shrink::<3>(&data, source, target).expect("shrinks");
            assert_eq!(out.len(), (target.0 * target.1 * 3) as usize);
            assert!(out.iter().all(|v| *v == 77), "{source:?} → {target:?}: {out:?}");
        }
    }

    /// A side over the resampling limit is refused before any work buffer is allocated.
    #[test]
    fn sides_over_the_resampling_limit_are_refused() {
        let wide = (super::MAX_RESAMPLING_SOURCE_SIDE + 1) as usize;
        assert_eq!(area_shrink::<1>(&vec![0_u8; wide], (wide as u32, 1), (10, 1)), None, "too wide");
        assert_eq!(area_shrink::<1>(&vec![0_u8; wide], (1, wide as u32), (1, 10)), None, "too tall");
    }

    #[test]
    fn malformed_shrinks_are_refused() {
        let data = vec![0_u8; 4 * 4];
        assert_eq!(area_shrink::<1>(&data, (4, 4), (4, 4)), None, "nothing shrinks");
        assert_eq!(area_shrink::<1>(&data, (4, 4), (5, 2)), None, "a side grows");
        assert_eq!(area_shrink::<1>(&data, (4, 4), (0, 2)), None, "an empty side");
        assert_eq!(area_shrink::<1>(&data[1..], (4, 4), (2, 2)), None, "data shorter than the source");
        assert_eq!(area_shrink::<3>(&data, (4, 4), (2, 2)), None, "data of another channel count");
    }
}

#[cfg(test)]
mod dash_tests {
    use super::{Affine, BezPath, Point, largest_stretch, usable_dash_pattern};

    fn line(length: f64) -> BezPath {
        let mut path = BezPath::new();
        path.move_to(Point::new(0.0, 0.0));
        path.line_to(Point::new(length, 0.0));
        path
    }

    /// The largest singular value: the scale of a uniform matrix, the larger axis of a
    /// non-uniform one, and more than either column's length under a shear.
    #[test]
    fn largest_stretch_is_the_largest_singular_value() {
        assert!((largest_stretch(&Affine::scale(4.0 / 3.0)) - 4.0 / 3.0).abs() < 1e-12);
        assert!((largest_stretch(&Affine::scale_non_uniform(0.25, 3.0)) - 3.0).abs() < 1e-12);
        assert!((largest_stretch(&Affine::rotate(0.7)) - 1.0).abs() < 1e-12);
        // [1 1; 0 1]: singular values are the golden ratio and its inverse.
        let shear = Affine::new([1.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
        assert!((largest_stretch(&shear) - (1.0 + 5f64.sqrt()) / 2.0).abs() < 1e-12);
        assert_eq!(largest_stretch(&Affine::scale(0.0)), 0.0);
        assert_eq!(largest_stretch(&Affine::scale(1e300)), f64::INFINITY);
        assert!(largest_stretch(&Affine::scale(f64::NAN)).is_nan());
    }

    /// ISO 32000-2 §8.4.3.6 gives dash lengths in user space; one whose period is under a tenth
    /// of a device pixel is drawn solid, as PDFium and MuPDF draw it, instead of being cut into
    /// pieces that only average out again. A period of a tenth of a pixel or more still dashes.
    #[test]
    fn a_period_under_a_tenth_of_a_device_pixel_is_drawn_solid() {
        let path = line(20.0);
        let at_96_dpi = Affine::scale(96.0 / 72.0);
        // `[.001 .001]` at 96 dpi: a period of 0.0027 px.
        assert!(usable_dash_pattern(&path, &[0.001, 0.001], &at_96_dpi).is_empty());
        // An odd-length pattern repeats once: `[.03]` is a period of 0.06 user units, 0.08 px.
        assert!(usable_dash_pattern(&path, &[0.03], &at_96_dpi).is_empty());
        // 0.125 px (`[3/64 3/64]`) and an ordinary 4 pt dash keep their pattern.
        assert_eq!(
            usable_dash_pattern(&path, &[0.046875, 0.046875], &at_96_dpi),
            vec![0.046875, 0.046875]
        );
        assert_eq!(
            usable_dash_pattern(&path, &[4.0, 4.0], &at_96_dpi),
            vec![4.0, 4.0]
        );
        // The same `[.001 .001]` enlarged 100 times is a 0.2 px period and dashes.
        assert_eq!(usable_dash_pattern(&path, &[0.001, 0.001], &Affine::scale(100.0)).len(), 2);
        // The period is measured along the device direction that stretches most, whatever the
        // path's own direction, so a matrix that stretches one axis enough keeps the pattern.
        let one_axis = Affine::scale_non_uniform(0.001, 100.0);
        assert_eq!(
            usable_dash_pattern(&path, &[0.001, 0.001], &one_axis).len(),
            2
        );
        // A degenerate or NaN matrix draws solid rather than dashing by a meaningless length.
        assert!(usable_dash_pattern(&path, &[4.0, 4.0], &Affine::scale(0.0)).is_empty());
        assert!(usable_dash_pattern(&path, &[4.0, 4.0], &Affine::scale(f64::NAN)).is_empty());
    }
}

/// Craft patch (skipped images): an image past `MAX_IMAGE_PIXELS` is left out and reported.
#[cfg(test)]
pub(crate) mod skipped_image_tests {
    use super::{
        Affine, Edges, ImageData, InterpreterWarning, LumaData, MAX_IMAGE_PIXELS, REFUSED_IMAGE_BUFFER, RasterSource,
        Renderer, image_scales, is_flat, raster_plan,
    };
    use crate::RenderCache;
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Once};

    fn luma(data: Vec<u8>, width: u32, height: u32) -> LumaData {
        LumaData {
            data,
            width,
            height,
            interpolate: false,
            one_bit: false,
            scale_factors: (1.0, 1.0),
        }
    }

    /// An image one row past 2^28 pixels, whose sides fit a pixmap and whose data fits its size.
    /// Its zeroed samples are never read, so the system need not back them with memory.
    fn over_the_limit() -> LumaData {
        let side = 1_u32 << 14;
        let samples = side as usize * (side as usize + 1);
        assert!(samples as u64 > MAX_IMAGE_PIXELS);
        luma(vec![0; samples], side, side + 1)
    }

    /// How many image warnings `draw` gives on a small canvas.
    fn image_warnings(draw: impl FnOnce(&mut Renderer)) -> usize {
        let count = Arc::new(AtomicUsize::new(0));
        let sink = count.clone();
        let mut renderer = Renderer::new(
            8,
            8,
            vello_cpu::RenderSettings::default(),
            &RenderCache::new(),
            None,
            false,
            Edges::ANTIALIASED,
            Arc::new(move |warning| {
                assert!(matches!(warning, InterpreterWarning::ImageDecodeFailure), "{warning:?}");
                sink.fetch_add(1, Ordering::Relaxed);
            }),
        );
        draw(&mut renderer);
        count.load(Ordering::Relaxed)
    }

    std::thread_local! {
        /// How many times this thread logged that an image keeps its resolution.
        static KEPT_LOGS: Cell<usize> = const { Cell::new(0) };
    }

    struct CountKeptLogs;

    impl log::Log for CountKeptLogs {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            true
        }

        fn log(&self, record: &log::Record<'_>) {
            if record.args().to_string().contains("retaining the original resolution") {
                KEPT_LOGS.set(KEPT_LOGS.get() + 1);
            }
        }

        fn flush(&self) {}
    }

    /// What `run` gives, and how many times it logged that an image keeps its resolution.
    pub(crate) fn with_kept_logs<T>(run: impl FnOnce() -> T) -> (T, usize) {
        static LOGGER: Once = Once::new();
        LOGGER.call_once(|| {
            log::set_logger(&CountKeptLogs).unwrap();
            log::set_max_level(log::LevelFilter::Warn);
        });
        KEPT_LOGS.set(0);
        let result = run();
        (result, KEPT_LOGS.get())
    }

    /// The image warnings of `draw`, and how many times it logged that an image keeps its
    /// resolution.
    fn warnings_and_kept_logs(draw: impl FnOnce(&mut Renderer)) -> (usize, usize) {
        with_kept_logs(|| image_warnings(draw))
    }

    /// Where [`tall`] is stretched across so far that its resampled size is past the pixel limit.
    const STRETCHED: Affine = Affine::new([40_000.0, 0.0, 0.0, 0.5, 0.0, 0.0]);

    /// A one-column image that is drawn at its own size when it is placed by [`STRETCHED`].
    fn tall() -> ImageData {
        ImageData::Luma(luma(vec![0; 16_400], 1, 16_400))
    }

    /// One pixel of four bytes and a mask of eight, with room for both and for one byte less.
    #[test]
    fn the_alpha_mask_of_a_kept_image_counts_toward_the_limit() {
        use super::{ErasedImage, ImageQuality, KEPT_IMAGE_BYTES, Mask, Pixmap, PreparedImage};

        for (most, expected) in [(12, (true, 12)), (11, (false, 0))] {
            let mut prepared = PreparedImage {
                pixels: Arc::new(Pixmap::new(1, 1)),
                quality: ImageQuality::Low,
                transform: Affine::IDENTITY,
                mask: Some(Mask::from_parts(vec![255; 8], 4, 2)),
                kept: false,
            };
            let before = KEPT_IMAGE_BYTES.replace(most);
            warnings_and_kept_logs(|r| {
                let (outcome, bytes) = r.image_outcome(Some(&mut prepared));
                assert_eq!((matches!(outcome, ErasedImage::Cleared(Some(_))), bytes), expected, "{most} bytes");
            });
            KEPT_IMAGE_BYTES.set(before);
        }
    }

    #[test]
    fn a_kept_resolution_is_logged_once_and_only_for_a_drawn_image() {
        let kept = |refused| {
            REFUSED_IMAGE_BUFFER.set(refused);
            warnings_and_kept_logs(|r| {
                r.ctx.set_transform(STRETCHED);
                r.draw_image(tall(), None);
            })
        };
        assert_eq!(kept(None), (0, 1));
        assert_eq!(kept(Some(0)), (1, 0), "its buffer is refused");
        assert_eq!(REFUSED_IMAGE_BUFFER.replace(None), None);
        let shrunk = warnings_and_kept_logs(|r| {
            r.ctx.set_transform(Affine::scale_non_uniform(1.0, 0.5));
            r.draw_image(tall(), None);
        });
        assert_eq!(shrunk, (0, 0));

        // An erase pass prepares an image too, and the draw prepares it again if its pixels were
        // not kept.
        let prepared_twice = warnings_and_kept_logs(|r| {
            assert!(r.prepare_image(tall(), None, STRETCHED).is_some());
            let image = r.prepare_image(tall(), None, STRETCHED).unwrap();
            r.draw_prepared_image(image);
        });
        assert_eq!(prepared_twice, (0, 1));
    }

    /// The mask is drawn when the image is prepared, and logged when the image is drawn.
    #[test]
    fn a_kept_resolution_of_an_alpha_mask_is_logged_when_its_image_is_drawn() {
        let masked = |refused| {
            REFUSED_IMAGE_BUFFER.set(refused);
            warnings_and_kept_logs(|r| {
                let mask = luma(vec![255; 16_400], 1, 16_400);
                let transform = Affine::scale_non_uniform(40_000.0, 8_200.0);
                let image = r.prepare_image_with_alpha_mask(ImageData::Luma(luma(vec![0], 1, 1)), mask, transform);
                assert_eq!(KEPT_LOGS.get(), 0, "not drawn yet");
                if let Some(image) = image {
                    r.draw_prepared_image(image);
                }
            })
        };
        assert_eq!(masked(None), (0, 1));
        assert_eq!(masked(Some(2)), (1, 0), "the buffer of the image, after two for its mask");
        assert_eq!(REFUSED_IMAGE_BUFFER.replace(None), None);
    }

    #[test]
    fn an_image_past_the_pixel_limit_is_reported() {
        let source = image_warnings(|r| r.draw_image(ImageData::Luma(over_the_limit()), None));
        assert_eq!(source, 1, "the image itself");

        let small = || ImageData::Luma(luma(vec![0], 1, 1));
        let alpha = image_warnings(|r| r.draw_image(small(), Some(over_the_limit())));
        assert_eq!(alpha, 1, "its alpha");
        let staging = image_warnings(|r| {
            assert!(r.prepare_image_with_alpha_mask(small(), over_the_limit(), Affine::IDENTITY).is_none());
        });
        assert_eq!(staging, 1, "the staging image of its alpha mask");
        // Within the pixel limit, but wider than a pixmap when it is drawn above its resolution.
        let wide = u32::from(u16::MAX) + 1;
        let enlarged = Affine::scale_non_uniform(f64::from(wide) * 1.5, 1.0);
        let staging = image_warnings(|r| {
            let alpha = luma(vec![255; wide as usize], wide, 1);
            assert!(r.prepare_image_with_alpha_mask(small(), alpha, enlarged).is_none());
        });
        assert_eq!(staging, 1, "an alpha mask that does not fit a pixmap");

        let stencil =
            image_warnings(|r| assert_eq!(r.stencil_ink(&over_the_limit(), [1, 2, 3], &Affine::IDENTITY, false), None));
        assert_eq!(stencil, 1, "a stencil's ink");
    }

    /// A one-row image with one sample more than a pixmap's side holds.
    fn too_wide() -> LumaData {
        luma(vec![255; 1 << 16], 1 << 16, 1)
    }

    /// The ink a stencil needs is three times its samples, so it is made only for a stencil that
    /// will be drawn.
    #[test]
    fn a_stencil_that_will_be_skipped_gets_no_ink() {
        let (full, shrunk) = (Affine::IDENTITY, Affine::scale_non_uniform(0.0001, 8.0));
        let framed = u32::from(u16::MAX) - 2;
        let in_a_frame = || luma(vec![255; framed as usize], framed, 1);
        for (what, stencil, transform, glyph, drawn) in [
            ("wide", too_wide(), full, false, false),
            ("wide, shrunk", too_wide(), shrunk, false, true),
            ("fits", in_a_frame(), full, false, true),
            ("no room for a glyph's frame", in_a_frame(), full, true, false),
            ("shrunk in a glyph", in_a_frame(), shrunk, true, true),
        ] {
            let warnings = image_warnings(|r| {
                let ink = r.stencil_ink(&stencil, [1, 2, 3], &transform, glyph);
                assert_eq!(ink.is_some(), drawn, "{what}");
            });
            assert_eq!(warnings, usize::from(!drawn), "{what}");
        }
    }

    #[test]
    fn the_raster_plan_counts_alpha_snapping_and_the_glyph_frame() {
        let size = |image: RasterSource, x: f64, y: f64| {
            let transform = Affine::scale_non_uniform(x, y);
            raster_plan(&image, &transform, image_scales(&transform)?).map(|(size, ..)| size)
        };
        let smooth = RasterSource {
            size: (1 << 16, 1 << 12),
            channels: 3,
            alpha: true,
            interpolate: true,
            one_bit: false,
            in_type3_glyph: false,
        };
        // The smooth shrink of so large an image fits its working memory without alpha only, and
        // the image is too wide to be drawn unshrunk.
        assert_eq!(size(RasterSource { alpha: false, ..smooth }, 0.25, 0.25), Some((1 << 14, 1 << 10)));
        assert_eq!(size(smooth, 0.25, 0.25), None);
        // Snapped to its own height it is shrunk along one axis only, which fits.
        let snapped = RasterSource { size: (1 << 16, 3000), ..smooth };
        assert_eq!(size(snapped, 1.0 / 64.0, 3000.25 / 3000.0), Some((1024, 3000)));

        // Exactly the most pixels, with no room for a frame.
        let side = 1 << 14;
        let sharp = RasterSource { size: (side, side), interpolate: false, one_bit: true, ..smooth };
        let glyph = RasterSource { in_type3_glyph: true, ..sharp };
        assert_eq!(size(sharp, 1.0, 1.0), Some((side, side)));
        assert_eq!(size(glyph, 1.0, 1.0), None);
        // As large on the device: the area shrink keeps its few columns, the smooth one does not.
        let stretched = RasterSource { size: (1 << 10, 2 * side), ..glyph };
        assert_eq!(size(stretched, 16.0, 0.5), Some((1 << 10, side)));
        assert_eq!(size(RasterSource { interpolate: true, ..stretched }, 16.0, 0.5), None);
    }

    /// The image is too wide as well, but is not looked at once its mask is refused.
    #[test]
    fn an_image_whose_alpha_mask_will_be_skipped_is_skipped_with_it() {
        let warnings = image_warnings(|r| {
            let image = ImageData::Luma(too_wide());
            assert!(r.prepare_image_with_alpha_mask(image, too_wide(), Affine::IDENTITY).is_none());
        });
        assert_eq!(warnings, 1);
    }

    /// As the interpreter does, divides each placement by the size of the image.
    #[test]
    fn a_flat_placement_is_flat_at_any_image_size() {
        let mut sizes = 0;
        for (width, height) in [(1.0, 1.0), (65536.0, 3.0), (7.0, 49.0), (641.0, 479.0)] {
            let per_sample = Affine::new([1.0 / width, 0.0, 0.0, -1.0 / height, 0.0, 1.0]);
            for flat in [
                [655360.0, 458752.0, 1310720.0, 917504.0, 0.0, 0.0],
                [0.1, 0.3, 0.2, 0.6, 5.0, 5.0],
                [40.0, 0.0, 10.0, 0.0, 0.0, 5.0],
                [0.0; 6],
            ] {
                assert!(is_flat(&(Affine::new(flat) * per_sample)), "{flat:?} at {width} x {height}");
            }
            for thin in [[1000.0, 0.0, 0.0, 1e-9, 0.0, 0.0], [1000.0, 1000.0, 1000.0, 1000.0 + 1e-9, 0.0, 0.0]] {
                assert!(!is_flat(&(Affine::new(thin) * per_sample)), "{thin:?} at {width} x {height}");
            }
            sizes += 1;
        }
        assert_eq!(sizes, 4);
    }

    #[test]
    fn an_image_within_the_limits_is_not_reported() {
        let drawn = image_warnings(|r| {
            r.draw_image(ImageData::Luma(luma(vec![0], 1, 1)), Some(luma(vec![255], 1, 1)));
            let ink = r.stencil_ink(&luma(vec![0, 255], 2, 1), [1, 2, 3], &Affine::IDENTITY, false);
            assert_eq!(ink, Some(vec![1, 2, 3, 1, 2, 3]));
        });
        assert_eq!(drawn, 0);
    }
}
