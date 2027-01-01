//! The box resolve of a supersampled target and the sRGB encoding of its pixels.

use crate::raster::{AuxPlanes, AuxTarget, Target, try_render, try_render_with_aux};
use crate::scene::{NO_PART, Scene};
use crate::shade::linear_to_srgb;
use crate::{Limits, RenderError, filled, for_each_chunk, for_each_chunk_pair, for_each_chunk_triple, map_collect};

/// An image of premultiplied RGBA pixels, row-major from the top row.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub data: Vec<[f32; 4]>,
}

/// A resolved image with its auxiliary outputs at the image's size.
#[derive(Clone, Debug, PartialEq)]
pub struct AuxImage {
    pub image: Image,
    pub aux: AuxPlanes,
}

/// Alpha above 1 that [`try_encode`] accepts as rounding from blending.
const ALPHA_SLACK: f32 = 1e-4;

/// The largest block [`try_resolve`] sums in `f32`.
const F32_SAMPLES: u64 = 256;

/// `w × h` as a length, when it fits `usize`.
fn area(w: u32, h: u32) -> Option<usize> {
    usize::try_from(u64::from(w) * u64::from(h)).ok()
}

/// Box-filter a supersampled target down by `k` per side: each output pixel is the mean of its
/// `k × k` premultiplied colors, and its depth is the mean of the covered subsamples' depths
/// (infinity where none is covered). A pixel whose `f32` sums overflow, and every pixel when a
/// block holds more than 256 subsamples (`k` over 16), is averaged in `f64`.
///
/// Returns [`RenderError::BadFactor`] when `k` is zero or does not divide both sides, and
/// [`RenderError::BadDataLength`] when the color or depth buffer does not hold width × height
/// values.
pub fn try_resolve(t: &Target, k: u32) -> Result<(Image, Vec<f32>), RenderError> {
    let (image, depth) = resolve(t, k, true)?;
    Ok((image, depth.unwrap_or_default()))
}

/// Box-filter the color and optionally store the mean depth.
fn resolve(t: &Target, k: u32, mean_depth: bool) -> Result<(Image, Option<Vec<f32>>), RenderError> {
    if k == 0 || !t.width.is_multiple_of(k) || !t.height.is_multiple_of(k) {
        return Err(RenderError::BadFactor { k, width: t.width, height: t.height });
    }
    let expected = area(t.width, t.height).ok_or(RenderError::TooLarge(t.width, t.height))?;
    for found in [t.color.len(), t.depth.len()] {
        if found != expected {
            return Err(RenderError::BadDataLength { expected, found });
        }
    }
    let (w, h) = (t.width / k, t.height / k);
    // Fits: at most `expected`.
    let out = area(w, h).unwrap_or(0);
    let mut img = Image { width: w, height: h, data: filled(out, [0.0; 4])? };
    let mut depth = if mean_depth { Some(filled(out, f32::INFINITY)?) } else { None };
    if out == 0 {
        return Ok((img, depth));
    }
    let n = (u64::from(k) * u64::from(k)) as f32;
    // An f32 sum drops the low bits of each sample as it grows, so a block of more than
    // `F32_SAMPLES` subsamples is averaged in f64.
    let wide = u64::from(k) * u64::from(k) > F32_SAMPLES;
    let resolve_row = |y: usize, row: &mut [[f32; 4]], mut drow: Option<&mut [f32]>| -> Result<(), RenderError> {
        for (x, pixel) in row.iter_mut().enumerate() {
            let mut d = f32::INFINITY;
            if wide {
                (*pixel, d) = mean_f64(t, k as usize, x, y);
                if let Some(drow) = &mut drow {
                    drow[x] = d;
                }
                continue;
            }
            let mut acc = [0.0f32; 4];
            let (mut dz, mut dn) = (0.0f32, 0.0f32);
            for j in 0..k as usize {
                for i in 0..k as usize {
                    let s = (y * k as usize + j) * t.width as usize + x * k as usize + i;
                    let c = t.color[s];
                    for q in 0..4 {
                        acc[q] += c[q];
                    }
                    if t.depth[s].is_finite() {
                        dz += t.depth[s];
                        dn += 1.0;
                    }
                }
            }
            *pixel = acc.map(|v| v / n);
            if dn > 0.0 {
                d = dz / dn;
            }
            // Large finite samples can overflow the f32 sums; such a pixel is averaged in f64.
            if !pixel.iter().all(|v| v.is_finite()) || d.is_nan() || (dn > 0.0 && d.is_infinite()) {
                (*pixel, d) = mean_f64(t, k as usize, x, y);
            }
            if let Some(drow) = &mut drow {
                drow[x] = d;
            }
        }
        Ok(())
    };
    if let Some(depth) = &mut depth {
        for_each_chunk_pair(&mut img.data, depth, w as usize, |y, row, drow| resolve_row(y, row, Some(drow)))?;
    } else {
        for_each_chunk(&mut img.data, w as usize, |y, row| resolve_row(y, row, None))?;
    }
    Ok((img, depth))
}

/// Resolve a supersampled target and its auxiliary outputs down by `k` per side. The color is
/// [`try_resolve`]'s, bit for bit. Each output pixel's depth, normal and part ID are copied
/// together from one subsample of its `k × k` block: the one with the smallest finite depth, the
/// first in row-major order on ties. A block with no surface gives ∞, `[0, 0, 0]` and
/// [`NO_PART`]; depths are not averaged and IDs are not mixed. The resolve does not allocate a
/// mean-depth buffer.
///
/// Returns the errors of [`try_resolve`], and [`RenderError::BadDataLength`] when an auxiliary
/// plane does not hold width × height values.
pub fn try_resolve_aux(t: &AuxTarget, k: u32) -> Result<AuxImage, RenderError> {
    let tt = &t.target;
    if k == 0 || !tt.width.is_multiple_of(k) || !tt.height.is_multiple_of(k) {
        return Err(RenderError::BadFactor { k, width: tt.width, height: tt.height });
    }
    let expected = area(tt.width, tt.height).ok_or(RenderError::TooLarge(tt.width, tt.height))?;
    for found in [tt.color.len(), tt.depth.len(), t.aux.depth.len(), t.aux.normal.len(), t.aux.part_id.len()] {
        if found != expected {
            return Err(RenderError::BadDataLength { expected, found });
        }
    }
    let (image, _) = resolve(tt, k, false)?;
    let (w, out) = (image.width as usize, image.data.len());
    let mut aux = AuxPlanes { depth: filled(out, f32::INFINITY)?, normal: filled(out, [0.0; 3])?, part_id: filled(out, NO_PART)? };
    if out == 0 {
        return Ok(AuxImage { image, aux });
    }
    let (k, tw) = (k as usize, tt.width as usize);
    for_each_chunk_triple(&mut aux.depth, &mut aux.normal, &mut aux.part_id, w, |y, drow, nrow, prow| {
        for x in 0..w {
            let mut best: Option<usize> = None;
            for j in 0..k {
                for i in 0..k {
                    let s = (y * k + j) * tw + x * k + i;
                    let z = t.aux.depth[s];
                    if z.is_finite() && best.is_none_or(|b| z < t.aux.depth[b]) {
                        best = Some(s);
                    }
                }
            }
            if let Some(s) = best {
                (drow[x], nrow[x], prow[x]) = (t.aux.depth[s], t.aux.normal[s], t.aux.part_id[s]);
            }
        }
        Ok(())
    })?;
    Ok(AuxImage { image, aux })
}

/// Output pixel (`x`, `y`) of a `k`-per-side resolve, summed in `f64`.
fn mean_f64(t: &Target, k: usize, x: usize, y: usize) -> ([f32; 4], f32) {
    let (mut acc, mut dz, mut dn) = ([0.0f64; 4], 0.0f64, 0u64);
    for j in 0..k {
        for i in 0..k {
            let s = (y * k + j) * t.width as usize + x * k + i;
            for (a, c) in acc.iter_mut().zip(t.color[s]) {
                *a += f64::from(c);
            }
            if t.depth[s].is_finite() {
                dz += f64::from(t.depth[s]);
                dn += 1;
            }
        }
    }
    let n = (k * k) as f64;
    let depth = if dn > 0 { (dz / dn as f64) as f32 } else { f32::INFINITY };
    (acc.map(|v| (v / n) as f32), depth)
}

/// A row of colors as [`try_resolve`] gives it at a factor of 1: a sum of one sample starts at 0,
/// so −0 becomes 0.
fn single_samples(row: &mut [[f32; 4]]) {
    for pixel in row {
        *pixel = pixel.map(|v| 0.0 + v);
    }
}

/// [`try_resolve`] for a target that is not used again. At a factor of 1 the target's buffers
/// become the image and its depth, so nothing is allocated.
fn resolve_owned(t: Target, k: u32) -> Result<(Image, Vec<f32>), RenderError> {
    if k != 1 {
        return try_resolve(&t, k);
    }
    let Target { width, height, mut color, mut depth } = t;
    for_each_chunk_pair(&mut color, &mut depth, width as usize, |_, row, drow| {
        single_samples(row);
        for d in drow {
            *d = if d.is_finite() { 0.0 + *d } else { f32::INFINITY };
        }
        Ok(())
    })?;
    Ok((Image { width, height, data: color }, depth))
}

/// [`try_resolve_aux`] for a target that is not used again, as [`resolve_owned`].
fn resolve_aux_owned(t: AuxTarget, k: u32) -> Result<AuxImage, RenderError> {
    if k != 1 {
        return try_resolve_aux(&t, k);
    }
    let AuxTarget { target: Target { width, height, mut color, .. }, mut aux } = t;
    let w = width as usize;
    for_each_chunk(&mut color, w, |_, row| {
        single_samples(row);
        Ok(())
    })?;
    for_each_chunk_triple(&mut aux.depth, &mut aux.normal, &mut aux.part_id, w, |_, drow, nrow, prow| {
        for ((d, n), p) in drow.iter_mut().zip(nrow).zip(prow) {
            if !d.is_finite() {
                (*d, *n, *p) = (f32::INFINITY, [0.0; 3], NO_PART);
            }
        }
        Ok(())
    })?;
    Ok(AuxImage { image: Image { width, height, data: color }, aux })
}

/// Convert premultiplied linear pixels to premultiplied sRGB-encoded pixels in place: each
/// color channel is divided by alpha, encoded with [`linear_to_srgb`] and multiplied by alpha
/// again. Alpha stays linear, and pixels with alpha of 1e-6 or less are left as they are.
///
/// Every pixel is checked before any is changed. Returns [`RenderError::BadPixel`] with the first
/// pixel whose channels are not finite, whose alpha is negative or over 1 (beyond rounding), or
/// whose color divided by its alpha is not finite,
/// and [`RenderError::BadDataLength`] when the image does not hold width × height pixels.
pub fn try_encode(img: &mut Image) -> Result<(), RenderError> {
    let expected = area(img.width, img.height).ok_or(RenderError::TooLarge(img.width, img.height))?;
    if img.data.len() != expected {
        return Err(RenderError::BadDataLength { expected, found: img.data.len() });
    }
    let bad = |p: &[f32; 4]| {
        !p.iter().all(|c| c.is_finite()) || p[3] < 0.0 || p[3] > 1.0 + ALPHA_SLACK || (p[3] > 1e-6 && !p[..3].iter().all(|c| (c / p[3]).is_finite()))
    };
    // A pixel that fails the checks above is written as NaN, so the first invalid pixel is
    // reported.
    let encoded: Vec<[f32; 4]> = map_collect(&img.data, |&p| {
        if bad(&p) {
            return [f32::NAN; 4];
        }
        let mut p = p;
        let a = p[3];
        if a > 1e-6 {
            for c in &mut p[..3] {
                *c = linear_to_srgb(*c / a) * a;
            }
        }
        p
    })?;
    if let Some(i) = encoded.iter().position(|p| !p.iter().all(|c| c.is_finite())) {
        return Err(RenderError::BadPixel(i));
    }
    img.data = encoded;
    Ok(())
}

/// Render a scene and resolve it by its supersampling factor ([`Scene::ssaa`], 0 read as 1):
/// the premultiplied linear image at output size and its depth. A factor that does not divide
/// the raster size is rejected before anything is rendered. A factor of 1 keeps the renderer's
/// color and depth buffers instead of allocating new ones.
pub fn try_render_cpu(s: &Scene, limits: &Limits) -> Result<(Image, Vec<f32>), RenderError> {
    let k = s.ssaa.max(1);
    if !s.width.is_multiple_of(k) || !s.height.is_multiple_of(k) {
        return Err(RenderError::BadFactor { k, width: s.width, height: s.height });
    }
    resolve_owned(try_render(s, limits)?, k)
}

/// [`try_render_with_aux`] and [`try_resolve_aux`] by the scene's supersampling factor, as
/// [`try_render_cpu`]: the image is [`try_render_cpu`]'s, bit for bit. The resolve's output
/// planes count toward the byte check of [`try_render_with_aux`], which runs before anything is
/// rendered. They count at a factor of 1 too, where the renderer's buffers are kept and no output
/// planes are allocated.
pub fn try_render_cpu_with_aux(s: &Scene, limits: &Limits) -> Result<AuxImage, RenderError> {
    let k = s.ssaa.max(1);
    if !s.width.is_multiple_of(k) || !s.height.is_multiple_of(k) {
        return Err(RenderError::BadFactor { k, width: s.width, height: s.height });
    }
    limits.check_aux(s.width, s.height, Some(k))?;
    resolve_aux_owned(try_render_with_aux(s, limits)?, k)
}

#[cfg(test)]
mod tests {
    use super::{AuxPlanes, AuxTarget, NO_PART, Target, resolve, resolve_aux_owned, resolve_owned, try_resolve, try_resolve_aux};

    fn bits(pixels: &[[f32; 4]]) -> Vec<[u32; 4]> {
        pixels.iter().map(|p| p.map(f32::to_bits)).collect()
    }

    /// A 4 × 2 target with colors and depths that a resolve by 1 changes: −0 and depths that are
    /// not finite.
    fn edge_values() -> Target {
        let color = (0u8..8).map(|i| [-0.0, f32::from(i) * 0.1, f32::MAX, 1.0]).collect();
        let depth = vec![0.5, -0.0, f32::INFINITY, f32::NEG_INFINITY, f32::NAN, f32::MAX, -3.0, f32::MIN_POSITIVE / 2.0];
        Target { width: 4, height: 2, color, depth }
    }

    #[test]
    fn an_owned_resolve_by_one_keeps_the_buffers_and_the_values() {
        let t = edge_values();
        let (want, want_depth) = try_resolve(&t, 1).unwrap();
        assert_ne!(bits(&want.data), bits(&t.color), "the resolve turns −0 into 0");
        let (color_at, depth_at) = (t.color.as_ptr(), t.depth.as_ptr());
        let (image, depth) = resolve_owned(t, 1).unwrap();
        assert_eq!((image.width, image.height), (4, 2));
        assert_eq!(bits(&image.data), bits(&want.data));
        let depth_bits = |d: &[f32]| d.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        assert_eq!(depth_bits(&depth), depth_bits(&want_depth));
        assert_eq!((image.data.as_ptr(), depth.as_ptr()), (color_at, depth_at), "the buffers are reused");
        // Other factors resolve as the borrowed call does.
        let (image, depth) = resolve_owned(edge_values(), 2).unwrap();
        let (want, want_depth) = try_resolve(&edge_values(), 2).unwrap();
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!((bits(&image.data), depth_bits(&depth)), (bits(&want.data), depth_bits(&want_depth)));
    }

    #[test]
    fn an_owned_auxiliary_resolve_by_one_keeps_the_buffers_and_the_values() {
        let target = || {
            let target = edge_values();
            let aux = AuxPlanes { depth: target.depth.clone(), normal: vec![[0.0, -0.0, -1.0]; 8], part_id: (0..8).collect() };
            AuxTarget { target, aux }
        };
        let t = target();
        let want = try_resolve_aux(&t, 1).unwrap();
        assert_eq!(want.aux.part_id, [0, 1, NO_PART, NO_PART, NO_PART, 5, 6, 7]);
        let at = (t.target.color.as_ptr(), t.aux.depth.as_ptr(), t.aux.normal.as_ptr(), t.aux.part_id.as_ptr());
        let got = resolve_aux_owned(t, 1).unwrap();
        assert_eq!(got, want);
        assert_eq!(bits(&got.image.data), bits(&want.image.data));
        let normal_bits = |normals: &[[f32; 3]]| normals.iter().map(|n| n.map(f32::to_bits)).collect::<Vec<_>>();
        assert_eq!(normal_bits(&got.aux.normal), normal_bits(&want.aux.normal), "−0 stays −0");
        let reused = (got.image.data.as_ptr(), got.aux.depth.as_ptr(), got.aux.normal.as_ptr(), got.aux.part_id.as_ptr());
        assert_eq!(reused, at, "the buffers are reused");
        // Other factors resolve as the borrowed call does.
        assert_eq!(resolve_aux_owned(target(), 2).unwrap(), try_resolve_aux(&target(), 2).unwrap());
    }

    #[test]
    fn a_color_only_resolve_does_not_allocate_mean_depth() {
        for depths in [[0.5; 4], [f32::MAX; 4], [f32::INFINITY; 4]] {
            let t = Target { width: 2, height: 2, color: vec![[1.0; 4], [2f32.powi(-24); 4], [2f32.powi(-24); 4], [0.0; 4]], depth: depths.to_vec() };
            for k in [1, 2] {
                let (image, depth) = resolve(&t, k, false).unwrap();
                let (expected, _) = try_resolve(&t, k).unwrap();
                assert!(depth.is_none());
                assert_eq!((image.width, image.height), (expected.width, expected.height));
                let bits = |pixels: Vec<[f32; 4]>| pixels.into_iter().map(|p| p.map(f32::to_bits)).collect::<Vec<_>>();
                assert_eq!(bits(image.data), bits(expected.data));
            }
        }
        let empty = Target { width: 0, height: 2, color: vec![], depth: vec![] };
        let (image, depth) = resolve(&empty, 2, false).unwrap();
        assert!(image.data.is_empty());
        assert!(depth.is_none());
    }

    #[test]
    fn the_auxiliary_resolve_keeps_the_color_resolve() {
        let n = 4u32;
        let len = (n * n) as usize;
        let t = Target { width: n, height: n, color: vec![[0.7; 4]; len], depth: vec![0.5; len] };
        let (img, _) = try_resolve(&t, n).unwrap_or_else(|e| panic!("{e:?}"));
        let aux = AuxPlanes { depth: vec![0.5; len], normal: vec![[0.0, 0.0, -1.0]; len], part_id: vec![NO_PART - 1; len] };
        let a = try_resolve_aux(&AuxTarget { target: t, aux }, n).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(a.image, img);
    }

    #[test]
    fn a_large_block_of_one_color_resolves_to_that_color() {
        // An f32 sum of 17 × 17 samples of 0.7 drifts past the tolerance; 17 is the first factor
        // averaged in f64.
        let n = 17u32;
        let len = (n * n) as usize;
        let t = Target { width: n, height: n, color: vec![[0.7; 4]; len], depth: vec![0.5; len] };
        let (img, depth) = try_resolve(&t, n).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(img.data[0].iter().all(|&c| (c - 0.7).abs() < 1e-6), "{:?}", img.data[0]);
        assert!((depth[0] - 0.5).abs() < 1e-6, "{}", depth[0]);
    }
}
