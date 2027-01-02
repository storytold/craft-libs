//! The device texture limit in one place: the largest side a texture may have, how much a large image is reduced
//! to fit it, and `fit_image` for any image past the limit. `average_image` reduces an image to any smaller size.

use craft_behavior::PixelSize;
use egui::{Color32, ColorImage, Context};

/// The largest texture side the library uploads.
pub const MAX_TEXTURE: u32 = 4096;

/// The texture side on this device: [`MAX_TEXTURE`], or the device's smaller limit (2048 on some older GPUs and
/// WebGL); past it egui asserts and the backend fails.
pub fn texture_side(ctx: &Context) -> u32 {
    u32::try_from(ctx.input(|input| input.max_texture_side)).unwrap_or(MAX_TEXTURE).clamp(1, MAX_TEXTURE)
}

/// How many document pixels per side one texel of the base texture holds for a document of `size` with textures at
/// most `side` per side: 1 when it fits.
pub fn texture_factor(size: PixelSize, side: u32) -> u32 {
    size.width.max(size.height).div_ceil(side.max(1)).max(1)
}

/// `image` reduced to at most `max_side` texels per side, or unchanged when it fits. The image is reduced by the
/// whole factor `texture_factor(size, max_side)`: each texel is the box average of `factor x factor` pixels (of
/// fewer at the right and bottom edges), averaged in egui's premultiplied values, so a transparent edge stays
/// clean. The result is `size.div_ceil(factor)`, at least 1 x 1. A whole factor keeps every reduced texel on whole
/// source pixels, so a later region update maps onto it exactly (`TextureStore::put_region`).
pub fn fit_image(image: ColorImage, max_side: u32) -> ColorImage {
    let factor = texture_factor(texels(image.size), max_side);
    if factor == 1 { image } else { reduce_image(&image, factor) }
}

/// `image` box-averaged by the whole `factor`, in premultiplied values.
pub fn reduce_image(image: &ColorImage, factor: u32) -> ColorImage {
    let f = factor.max(1) as usize;
    let [w, h] = image.size;
    let (rw, rh) = (w.div_ceil(f).max(1), h.div_ceil(f).max(1));
    let mut pixels = Vec::with_capacity(rw * rh);
    for ry in 0..rh {
        for rx in 0..rw {
            let (x0, y0) = (rx * f, ry * f);
            let (x1, y1) = ((x0 + f).min(w), (y0 + f).min(h));
            let mut sum = [0u64; 4];
            for y in y0..y1 {
                for pixel in &image.pixels[y * w + x0..y * w + x1] {
                    for (total, channel) in sum.iter_mut().zip(pixel.to_array()) {
                        *total += u64::from(channel);
                    }
                }
            }
            let count = ((x1 - x0) * (y1 - y0)).max(1) as u64;
            let mean = sum.map(|total| u8::try_from((total + count / 2) / count).unwrap_or(u8::MAX));
            pixels.push(Color32::from_rgba_premultiplied(mean[0], mean[1], mean[2], mean[3]));
        }
    }
    ColorImage::new([rw, rh], pixels)
}

/// `image` reduced to `size` texels, each the average of the area of `image` it covers, in premultiplied values: for a
/// picture drawn smaller than it is, since a texture has no mipmaps. A side is never enlarged and is at least one
/// texel. An image without pixels is returned unchanged.
pub fn average_image(image: &ColorImage, size: [usize; 2]) -> ColorImage {
    let [width, height] = image.size;
    let (to_width, to_height) = (size[0].clamp(1, width.max(1)), size[1].clamp(1, height.max(1)));
    let whole = width > 0 && height > 0 && width.checked_mul(height) == Some(image.pixels.len());
    if !whole || [to_width, to_height] == image.size {
        return image.clone();
    }
    let (across, down) = (spans(width, to_width), spans(height, to_height));
    let area = (width as f64 / to_width as f64) * (height as f64 / to_height as f64);
    let mut pixels = Vec::with_capacity(to_width * to_height);
    let mut sums = vec![[0.0_f64; 4]; to_width];
    for rows in &down {
        sums.fill([0.0; 4]);
        for &(y, tall) in rows {
            let line = &image.pixels[y * width..(y + 1) * width];
            for (sum, columns) in sums.iter_mut().zip(&across) {
                for &(x, wide) in columns {
                    for (total, channel) in sum.iter_mut().zip(line[x].to_array()) {
                        *total += f64::from(channel) * tall * wide;
                    }
                }
            }
        }
        pixels.extend(sums.iter().map(|sum| {
            let [r, g, b, a] = sum.map(|total| (total / area).round() as u8);
            Color32::from_rgba_premultiplied(r, g, b, a)
        }));
    }
    ColorImage::new([to_width, to_height], pixels)
}

/// For each of `to` equal parts of a line of `from` pixels, the pixels it covers and how much of each.
fn spans(from: usize, to: usize) -> Vec<Vec<(usize, f64)>> {
    let step = from as f64 / to as f64;
    (0..to)
        .map(|part| {
            let (start, end) = (part as f64 * step, (part + 1) as f64 * step);
            let covered = |at: usize| end.min((at + 1) as f64) - start.max(at as f64);
            (start as usize..from.min(end.ceil() as usize)).map(|at| (at, covered(at))).filter(|(_, share)| *share > 0.0).collect()
        })
        .collect()
}

/// An image size in texels, saturating.
pub(super) fn texels(size: [usize; 2]) -> PixelSize {
    let [width, height] = size.map(|n| u32::try_from(n).unwrap_or(u32::MAX));
    PixelSize::new(width, height)
}
