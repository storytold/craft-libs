use super::ATOMIC;
use super::input_resize::sampled_input;
use crate::{CookContext, CookResult, NodeDefinition, node};
use craft_material_document::OutputFormat;
use craft_texture::{Image, Kind, Limits};
use std::future::Future;

/// The destination grid is the size of the intensity map. The source can have a larger grid.
#[derive(Clone, Copy)]
pub struct WarpSampling {
    pub step: [f32; 2],
    pub tiling: [bool; 2],
    pub destination: OutputFormat,
}

impl WarpSampling {
    pub(super) const BASE_RESOLUTION: f32 = 256.0;

    pub fn new(width: u32, height: u32, intensity: f32, angle: f32, tiling: [bool; 2], destination: OutputFormat) -> Self {
        let radians = angle * std::f32::consts::TAU;
        // The quarter turn rounds in radians before evaluating the sine
        let component = |phase: f32| crate::function::truncate_float(f64::from(phase).sin());
        let direction = if radians == 0.0 { [1.0, 0.0] } else { [component(radians + std::f32::consts::FRAC_PI_2), component(radians)] };
        let strength = intensity / Self::BASE_RESOLUTION;
        let (width, height) = (width as f32, height as f32);
        let shorter = width.min(height);
        let step = [direction[0] * strength * (shorter / width), direction[1] * strength * (shorter / height)];
        Self { step, tiling, destination }
    }
}

/// Runs a warp of the first image by the second on a device, or returns `None` to leave it to the CPU.
pub type WarpDispatch<'a> = dyn FnMut(&Image, &Image, WarpSampling) -> Result<Option<Image>, String> + 'a;

pub(super) fn definition() -> NodeDefinition {
    node("directional_warp", "Directional warp", ATOMIC)
        .desc("Offsets the input along a direction, by an intensity map.")
        .atomic()
        .any_in("input", "Input")
        .gray_in("intensity_input", "Intensity input")
        .float("intensity", "Intensity", 10.0, 0.0, 64.0)
        .slider_range(0.0, 20.0)
        .angle("angle", "Warp angle", 0.0)
        .boolean("nearest", "Filtering", false)
        .modes(["Nearest", "Bilinear"])
        .float("map_offset", "Intensity map offset", 0.0, 0.0, 1.0)
        .any_out()
        .cook(directional_warp)
}

fn directional_warp(context: &CookContext) -> CookResult {
    directional_warp_with(context, &mut |_, _, _| Ok(None))
}

/// Evaluate a directional warp. `dispatch` can supply the image from a device. It is called only for a bilinear warp
/// without an offset whose intensity map has the output size, and the CPU draws the image when it returns `None`.
pub fn directional_warp_with(context: &CookContext, dispatch: &mut WarpDispatch<'_>) -> CookResult {
    let target = [context.w, context.h].map(|side| side.clamp(1, craft_texture::MAX_SIDE));
    let tiling = context.tiling_axes();
    let (nearest, offset) = (context.b("nearest"), context.f("map_offset"));
    let (image, format) = if nearest { (nearest_source(context), context.format) } else { sampled_input(context, 0) };
    let (map, map_format) = sampled_input(context, 1);
    let map = map.to_gray();
    let same_size = [map.width(), map.height()] == target;
    let sampling = WarpSampling::new(target[0], target[1], context.f("intensity"), context.f("angle"), tiling, context.format);

    // The device warps and the gray sampler filter bilinearly without an offset
    let plain = !nearest && offset == 0.0;
    if plain
        && same_size
        && let Some(output) = dispatch(&image, &map, sampling)?
    {
        return Ok(vec![output]);
    }

    let source_uv = |x, y| warped_uv(x, y, target, &map, map_format, sampling, offset);
    if nearest {
        return Ok(vec![Image::generate(context.w, context.h, image.kind(), |x, y| {
            let uv = source_uv(x, y);
            image.sample_nearest_axes(uv[0], uv[1], tiling)
        })]);
    }

    if plain && let Some(source) = crate::texture_sampler::NormalizedGray::new(&image, [context.w, context.h]) {
        return Ok(vec![Image::gray(context.w, context.h, |x, y| source.sample(source_uv(x, y), tiling))]);
    }

    Ok(vec![Image::generate(context.w, context.h, image.kind(), |x, y| {
        crate::texture_sampler::sample(&image, source_uv(x, y), tiling, format, None)
    })])
}

// Nearest lookups use the connected source to avoid filtering before the warp
fn nearest_source(context: &CookContext<'_>) -> Image {
    context.input(0).cloned().unwrap_or_else(|| Image::filled(1, 1, Kind::Gray, [0.0; 4]))
}

/// The source position of output pixel `(x, y)`: shifted along the warp direction by the map value less `offset`.
fn warped_uv(x: u32, y: u32, target: [u32; 2], map: &Image, format: OutputFormat, sampling: WarpSampling, offset: f32) -> [f32; 2] {
    let (u, v) = ((x as f32 + 0.5) / target[0] as f32, (y as f32 + 0.5) / target[1] as f32);
    let amount = if [map.width(), map.height()] == target {
        map.get_gray(i64::from(x), i64::from(y), false)
    } else {
        crate::texture_sampler::sample(map, [u, v], sampling.tiling, format, None)[0]
    } - offset;
    [sampling.step[0].mul_add(amount, u), sampling.step[1].mul_add(amount, v)]
}

/// Generate and store bounded spans, so neither a wide row nor destination rounding monopolizes the browser.
async fn sliced_image<F: Future<Output = bool>>(
    size: (u32, u32),
    kind: Kind,
    format: Option<OutputFormat>,
    proceed: &mut impl FnMut() -> F,
    pixel: impl Fn(u32, u32) -> [f32; 4],
) -> Result<Image, String> {
    let (w, h) = size;
    let limits = Limits::default();
    let mut data = Vec::new();
    data.try_reserve_exact(limits.check(w, h, kind).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    for y in 0..h {
        for start in (0..w).step_by(512) {
            if !proceed().await {
                return Err("cook cancelled".into());
            }
            for x in start..(start + 512).min(w) {
                let value = pixel(x, y);
                let stored = format.map_or(value, |format| crate::output_precision::store_pixel(value, format));
                data.extend_from_slice(&stored[..kind.channels()]);
            }
        }
    }
    let image = Image::from_data(w, h, kind, data, &limits).map_err(|e| e.to_string())?;
    Ok(image.with_integer_sampling(format.is_some_and(crate::output_precision::integer_sampling)))
}

async fn sliced_input<F: Future<Output = bool>>(
    context: &CookContext<'_>,
    port: usize,
    target: (u32, u32),
    proceed: &mut impl FnMut() -> F,
) -> Result<(Image, OutputFormat), String> {
    let Some(input) = context.input(port) else { return Ok((Image::filled(1, 1, Kind::Gray, [0.0; 4]), context.format)) };
    let mut image = input.clone();
    let mut format = context.input_formats.get(port).copied().unwrap_or(if image.integer_sampling() { OutputFormat::U16 } else { OutputFormat::F32 });
    if super::input_resize::direct_sample((image.width(), image.height()), target) {
        return Ok((image, format));
    }
    let storage = super::input_resize::working_format(format, context.format);
    let tiling = context.tiling_axes();
    while (image.width(), image.height()) != target {
        let size = crate::texture_sampler::next_filter_size((image.width(), image.height()), target);
        let inv = [1.0 / size.0 as f32, 1.0 / size.1 as f32];
        image = sliced_image(size, image.kind(), Some(storage), proceed, |x, y| {
            let uv = [(x as f32 + 0.5) * inv[0], (y as f32 + 0.5) * inv[1]];
            crate::texture_sampler::sample(&image, uv, tiling, format, None)
        })
        .await?;
        format = storage;
    }
    Ok((image, format))
}

/// Cook a directional warp at authored size, including input mips and output precision, on a cooperative host.
pub async fn directional_warp_sliced<F: Future<Output = bool>>(context: &CookContext<'_>, mut proceed: impl FnMut() -> F) -> CookResult {
    let target = craft_texture::clamp_size(context.w, context.h);
    let (nearest, offset) = (context.b("nearest"), context.f("map_offset"));
    let (image, format) = if nearest { (nearest_source(context), context.format) } else { sliced_input(context, 0, target, &mut proceed).await? };
    let (map, map_format) = sliced_input(context, 1, target, &mut proceed).await?;
    let map = if map.is_gray() {
        map
    } else {
        sliced_image((map.width(), map.height()), Kind::Gray, None, &mut proceed, |x, y| [map.get_gray(x.into(), y.into(), false); 4]).await?
    };
    let tiling = context.tiling_axes();
    let sampling = WarpSampling::new(target.0, target.1, context.f("intensity"), context.f("angle"), tiling, context.format);
    let packed = if nearest || offset != 0.0 {
        None
    } else {
        crate::texture_sampler::NormalizedGray::new_sliced(&image, [target.0, target.1], &mut proceed).await?
    };
    let output = sliced_image(target, image.kind(), Some(context.format), &mut proceed, |x, y| {
        let uv = warped_uv(x, y, [target.0, target.1], &map, map_format, sampling, offset);
        match &packed {
            Some(gray) => [gray.sample(uv, tiling); 4],
            None if nearest => image.sample_nearest_axes(uv[0], uv[1], tiling),
            None => crate::texture_sampler::sample(&image, uv, tiling, format, None),
        }
    })
    .await?;

    Ok(vec![output])
}

#[cfg(test)]
mod offset_tests {
    use super::*;
    use crate::resolve_params;
    use craft_material_document::Value;
    use std::collections::BTreeMap;

    fn warped(map: f32, offset: f32, nearest: bool) -> Image {
        // A ramp so any shift changes the pixels
        let inputs = [Some(Image::gray(16, 1, |x, _| x as f32 / 15.0)), Some(Image::gray(16, 1, |_, _| map))];
        let params = resolve_params(
            &definition(),
            &BTreeMap::from([
                ("intensity".into(), Value::Float(10.0)),
                ("map_offset".into(), Value::Float(offset)),
                ("nearest".into(), Value::Bool(nearest)),
            ]),
        );
        let vars = BTreeMap::new();
        let context = CookContext {
            input_formats: &[OutputFormat::F32, OutputFormat::F32],
            format: OutputFormat::F32,
            w: 16,
            h: 1,
            seed: 0,
            tile: true,
            inputs: &inputs,
            params: &params,
            resource: &|_| None,
            vars: &vars,
        };
        directional_warp(&context).unwrap().remove(0)
    }

    #[test]
    fn the_map_offset_is_subtracted_before_the_shift() {
        let still = warped(0.0, 0.0, false);
        let shifted = warped(0.5, 0.0, false);
        let cancelled = warped(0.5, 0.5, false);
        let row = |image: &Image| (0..16).map(|x| image.get_gray(x, 0, false)).collect::<Vec<_>>();

        assert_ne!(row(&shifted), row(&still), "a map value shifts the input");
        assert_eq!(row(&cancelled), row(&still), "an equal offset cancels the shift");
    }

    #[test]
    fn nearest_filtering_returns_only_source_values() {
        let source: Vec<f32> = (0..16).map(|x| x as f32 / 15.0).collect();
        let image = warped(0.3, 0.0, true);

        assert!((0..16).all(|x| source.contains(&image.get_gray(x, 0, false))), "no blended values");
    }

    #[test]
    fn nearest_filtering_reads_a_smaller_source_unblended() {
        let inputs = [Some(Image::gray(2, 1, |x, _| x as f32)), Some(Image::gray(4, 1, |_, _| 0.0))];
        let params = resolve_params(&definition(), &BTreeMap::from([("nearest".into(), Value::Bool(true))]));
        let vars = BTreeMap::new();
        let context = CookContext {
            input_formats: &[OutputFormat::F32, OutputFormat::F32],
            format: OutputFormat::F32,
            w: 4,
            h: 1,
            seed: 0,
            tile: false,
            inputs: &inputs,
            params: &params,
            resource: &|_| None,
            vars: &vars,
        };
        let image = directional_warp(&context).unwrap().remove(0);

        assert!((0..4).all(|x| [0.0, 1.0].contains(&image.get_gray(x, 0, false))), "only the source's own values");
    }
}
