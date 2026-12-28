use crate::CookContext;
use craft_material_document::OutputFormat;
use craft_texture::{Image, Kind};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InputResize {
    Copy,
    Filter,
    Levels,
    Sampled,
}

pub(crate) fn resized_input(context: &CookContext, port: usize, mode: InputResize) -> Option<Image> {
    resized_texture(context, port, mode).map(|(image, _)| image)
}

pub(super) fn blur_input(context: &CookContext, intensity: f32) -> (Image, OutputFormat) {
    // A zero intensity copies through the destination format. Even a subpixel blur uses the working precision.
    let mode = if intensity == 0.0 { InputResize::Copy } else { InputResize::Filter };
    resized_texture(context, 0, mode).unwrap_or_else(|| (Image::filled(context.w, context.h, Kind::Gray, [0.0; 4]), OutputFormat::F32))
}

pub(super) fn sampled_input(context: &CookContext, port: usize) -> (Image, OutputFormat) {
    resized_texture(context, port, InputResize::Sampled)
        .unwrap_or_else(|| (Image::filled(context.w, context.h, Kind::Gray, [0.0; 4]), context.format))
}

fn clear_zero_signs(pixel: [f32; 4]) -> [f32; 4] {
    pixel.map(|v| if v == 0.0 { 0.0 } else { v })
}

/// Color conversion preserves negative zero in every channel when all three RGB signs are negative.
pub(super) fn converted_color(pixel: [f32; 4]) -> [f32; 4] {
    if pixel[..3].iter().any(|v| v.is_sign_positive()) { clear_zero_signs(pixel) } else { pixel }
}

fn resized_texture(context: &CookContext, port: usize, mode: InputResize) -> Option<(Image, OutputFormat)> {
    let mut image = context.input(port)?.clone();
    let mut source = context.input_formats.get(port).copied().unwrap_or(if image.integer_sampling() { OutputFormat::U16 } else { OutputFormat::F32 });
    let target = craft_texture::clamp_size(context.w, context.h);
    let size = (image.width(), image.height());
    // A sampled filter can take its final taps directly from an input up to one level larger on either axis.
    if size == target || mode == InputResize::Sampled && direct_sample(size, target) {
        return Some((image, source));
    }
    let storage = if mode == InputResize::Copy { context.format } else { working_format(source, context.format) };
    loop {
        let current = (image.width(), image.height());
        let (w, h) = crate::texture_sampler::next_filter_size(current, target);
        image = crate::texture_sampler::resize_input_level(&image, w, h, source, context.tiling_axes());
        // A final reduction can feed the Levels curve directly. An enlargement stores the
        // filtered texels first, which matters when the working image uses half precision.
        if mode == InputResize::Levels && (w, h) == target && w <= current.0 && h <= current.1 {
            return Some((image, source));
        }
        image = crate::output_precision::apply(image, storage);
        if (w, h) == target {
            return Some((image, storage));
        }
        source = storage;
    }
}

pub(super) fn direct_sample(size: (u32, u32), target: (u32, u32)) -> bool {
    (target.0..=target.0.saturating_mul(2)).contains(&size.0) && (target.1..=target.1.saturating_mul(2)).contains(&size.1)
}

pub(super) fn working_format(source: OutputFormat, destination: OutputFormat) -> OutputFormat {
    use OutputFormat::*;
    match (source, destination) {
        (F32, _) | (_, F32) => F32,
        (F16, _) | (_, F16) => F16,
        (U8, U8) => U8,
        _ => U16,
    }
}
