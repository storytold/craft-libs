use craft_material_document::{OutputFormat, Value};
use craft_texture::{Image, Kind, Limits};
use rayon::prelude::*;
use std::sync::Arc;

use super::{
    bitmap, blend,
    coordinates::PixelPlanes,
    footprint::Footprint,
    gpu_raster::{GpuRaster, TILE_SIDE},
    pattern_inputs::PatternInputs,
    pattern_stamp::{DrawRun, PatternStamp},
    raster_bounds::RasterBounds,
    raster_plan::RasterPlan,
    region::Region,
    shape,
    stamp_coordinates::StampCoordinates,
};
use crate::atomic::input_resize::{InputResize, resized_input};
use crate::function::flush_subnormal;
use crate::{
    CookContext,
    atomic::{BlurExecution, MaterialImage, MaterialInput, MaterialPlane, check_cancel},
};

// Keep the existing allowance on smaller images and the same allowed overdraw per pixel on larger ones
const REFERENCE_SAMPLES: u64 = 256_000_000;
const REFERENCE_PIXELS: u64 = 2048 * 2048;
const MAX_STAMP_COPIES: u64 = 1_048_576;
pub(super) const MIN_STAMP_SIZE: f32 = 1e-8;

/// The error of [`render`] when the device keeps the stamps that it drew and cannot give them back.
pub(super) const ACCUMULATOR_LOST: &str = "pattern accumulator could not be read";

pub(super) struct RasterWork {
    pub background: Option<Image>,
    pub device_background: Option<Arc<MaterialImage>>,
    pub device_execution: Option<BlurExecution>,
    pub streaming: bool,
    samples_left: u64,
    copies_left: u64,
    mipmaps: bitmap::Mipmaps,
}

pub(super) fn limits(width: u32, height: u32) -> (u64, u64) {
    let (width, height) = craft_texture::clamp_size(width, height);
    let pixels = u64::from(width) * u64::from(height);
    (REFERENCE_SAMPLES * pixels.max(REFERENCE_PIXELS) / REFERENCE_PIXELS, MAX_STAMP_COPIES)
}

impl RasterWork {
    pub fn new(width: u32, height: u32) -> Self {
        let (samples_left, copies_left) = limits(width, height);
        Self {
            background: None,
            device_background: None,
            device_execution: None,
            streaming: false,
            samples_left,
            copies_left,
            mipmaps: bitmap::Mipmaps::new(),
        }
    }

    fn charge_samples(&mut self, samples: u64) -> Result<(), &'static str> {
        self.samples_left = self.samples_left.checked_sub(samples).ok_or("pattern rendering exceeded its pixel budget")?;
        Ok(())
    }
}

/// `None` when there is no executor or it cannot draw the stamps.
pub(super) fn render_gpu(
    inputs: &PatternInputs<'_>,
    groups: &[DrawRun<'_>],
    opacities: &Result<Vec<f32>, String>,
    format: OutputFormat,
    runtime_image_selector: bool,
    work: &mut RasterWork,
) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
    let PatternInputs { context, background, device_inputs, cancel, .. } = *inputs;
    let executor = inputs.executor?;
    let (width, height) = craft_texture::clamp_size(context.w, context.h);
    let kind = if context.b("color_mode") { Kind::Color } else { Kind::Gray };
    let previous = work.device_background.clone();
    let source = previous.as_deref().map(MaterialInput::Device).or_else(|| {
        context
            .input(0)
            .map(MaterialInput::Host)
            .or_else(|| background.map(MaterialInput::Device))
            .or_else(|| device_inputs.first().copied().flatten().map(MaterialInput::Device))
    });
    let images: Vec<_> = (1..context.inputs.len().max(device_inputs.len()))
        .map(|i| context.input(i).map(MaterialInput::Host).or_else(|| device_inputs.get(i).copied().flatten().map(MaterialInput::Device)))
        .collect();
    let mut input_formats = context.input_formats.to_vec();
    let source_format = if previous.is_some() {
        OutputFormat::F32
    } else {
        input_formats.first().copied().unwrap_or_else(|| source.map_or(OutputFormat::U16, stored_format))
    };
    if let Some(first) = input_formats.first_mut() {
        *first = source_format;
    }
    let device_formats = images
        .iter()
        .rposition(|input| matches!(input, Some(MaterialInput::Device(_))))
        .map_or_else(|| usize::from(matches!(source, Some(MaterialInput::Device(_)))), |slot| slot + 2);
    input_formats.extend(
        std::iter::once(source_format)
            .chain(images.iter().map(|input| input.map_or(OutputFormat::U16, stored_format)))
            .take(device_formats)
            .skip(input_formats.len()),
    );
    let resize_format = if source.is_some() {
        match (source_format, context.format) {
            (OutputFormat::F32, _) | (_, OutputFormat::F32) => OutputFormat::F32,
            (OutputFormat::F16, _) | (_, OutputFormat::F16) => OutputFormat::F16,
            (OutputFormat::U8, OutputFormat::U8) => OutputFormat::U8,
            _ => OutputFormat::U16,
        }
    } else {
        format
    };
    let mut background = context.v4("background");
    if kind == Kind::Gray {
        background[0] = (background[0] + background[1] + background[2]) / 3.0;
    }
    if source.is_some_and(|source| source.kind() != kind) {
        background = [0.0; 4];
    }
    background = background.map(flush_subnormal);
    if !background.iter().all(|value| value.is_finite()) {
        return None;
    }

    let batch = GpuRaster {
        size: [width, height],
        kind,
        background,
        source: source.filter(|source| source.kind() == kind),
        images,
        input_formats,
        resize_format,
        tiling: context.tiling_axes(),
        stamps: Vec::new(),
        tiles: Vec::new(),
    };
    let mut plan = RasterPlan::new(batch, executor, cancel);
    let saved_samples = work.samples_left;
    let saved_copies = work.copies_left;
    let planned = draw(inputs, groups, opacities, false, runtime_image_selector, work, Some(&mut plan));

    // A declined device job leaves the work allowances of the CPU intact
    let charged_samples = work.samples_left;
    let charged_copies = work.copies_left;
    work.samples_left = saved_samples;
    work.copies_left = saved_copies;
    planned.ok()?;
    let result = plan.finish(format)?;
    work.samples_left = charged_samples;
    work.copies_left = charged_copies;
    Some(result)
}

pub(super) fn render(
    inputs: &PatternInputs<'_>,
    groups: &[DrawRun<'_>],
    opacities: &Result<Vec<f32>, String>,
    nonfinite_gray_opacity: bool,
    runtime_image_selector: bool,
    work: &mut RasterWork,
) -> Result<Image, String> {
    let PatternInputs { context, background, device_inputs, .. } = *inputs;
    if let Some(previous) = work.device_background.take() {
        work.background = Some(inputs.read_device(&previous, ACCUMULATOR_LOST)?.clone());
    }
    let mut images = context.inputs.to_vec();
    let mut input_formats = context.input_formats.to_vec();
    if work.background.is_none()
        && context.input(0).is_none()
        && let Some(background) = background.or_else(|| device_inputs.first().copied().flatten())
    {
        let kind = if context.b("color_mode") { Kind::Color } else { Kind::Gray };
        if background.kind == kind {
            if images.is_empty() {
                images.push(None);
            }
            images[0] = Some(inputs.read_device(background, "pattern background could not be read")?.clone());
            if input_formats.is_empty() {
                input_formats.push(background.format);
            }
        } else {
            let (width, height) = craft_texture::clamp_size(context.w, context.h);
            work.background = Some(Image::filled(width, height, kind, [0.0; 4]));
        }
    }
    let context = CookContext { inputs: &images, input_formats: &input_formats, ..*context };
    let inputs = PatternInputs { context: &context, ..*inputs };
    let image = draw(&inputs, groups, opacities, nonfinite_gray_opacity, runtime_image_selector, work, None)?;
    inputs.check_cancel()?;
    image.ok_or_else(|| "pattern rasterizer returned no image".into())
}

/// Draw the stamps on the CPU, or add them to `plan`. Returns no image for a plan.
#[allow(clippy::cognitive_complexity, reason = "the checks of each stamp and its pixel loop, moved as is from MaterialCraft")]
fn draw(
    inputs: &PatternInputs<'_>,
    groups: &[DrawRun<'_>],
    opacities: &Result<Vec<f32>, String>,
    nonfinite_gray_opacity: bool,
    runtime_image_selector: bool,
    work: &mut RasterWork,
    mut plan: Option<&mut RasterPlan<'_>>,
) -> Result<Option<Image>, String> {
    let PatternInputs { context, base_level_only, device_inputs, cancel, .. } = *inputs;
    let (width, height) = craft_texture::clamp_size(context.w, context.h);
    let kind = if context.b("color_mode") { Kind::Color } else { Kind::Gray };
    let background = if plan.is_some() {
        None
    } else if let Some(previous) = work.background.take() {
        Some(previous)
    } else if context.input(0).is_some_and(|image| image.kind() != kind) {
        Some(Image::filled(width, height, kind, [0.0; 4]))
    } else {
        Some(resized_input(context, 0, InputResize::PatternBackground).unwrap_or_else(|| {
            let mut color = context.v4("background");
            if kind == Kind::Gray {
                color[0] = (color[0] + color[1] + color[2]) / 3.0;
            }
            Image::filled(width, height, kind, color.map(flush_subnormal))
        }))
    };
    if groups.iter().all(DrawRun::is_empty) {
        return Ok(background);
    }

    let channels = kind.channels();
    let opacities = opacities.as_ref().map_err(Clone::clone)?;
    let integer_sampling = background.as_ref().is_some_and(Image::integer_sampling);
    let mut data = background.map(|image| Arc::clone(image.shared_data()));
    let mut pixels = data.as_mut().map(Arc::make_mut);
    let render_region = Region::new(context.v4("render_region"))?;
    let span = render_region.period();
    let pixel_size = [span[0] / width as f32, span[1] / height as f32];
    let axes = context.tiling_axes();
    let cull_outside = context.b("cull_outside");
    let tile_region = Region::tiling(context.v4("tiling_region"), axes, cull_outside)?;

    let mut traversal = groups.iter().flat_map(DrawRun::draws);
    let mut ordered = Vec::new();
    // A runtime image selector reserves the wired slots in port order. Fixed slots acquire their ranks on first use.
    let mut bitmap_ranks = if runtime_image_selector { std::array::from_fn(|index| 256 + index as i32) } else { [0; crate::MAX_IMAGE_INPUTS] };
    let mut next_rank = 256;
    let mut draw_order = |stamp: &PatternStamp| {
        let mut rank = stamp.pattern;
        let mut filtering = 0;
        if rank >= 256
            && let Some(slot) = bitmap_ranks.get_mut((rank - 256) as usize)
        {
            if *slot == 0 {
                *slot = next_rank;
                next_rank += 1;
            }
            rank = *slot;
            filtering = stamp.filtering;
        }
        (rank, filtering, stamp.blend != 0)
    };
    if !traversal.clone().map(|(stamp, _)| draw_order(stamp)).is_sorted() {
        // Assign the remaining ranks in traversal order before the sort compares stamps.
        for draw in traversal.by_ref() {
            draw_order(draw.0);
            ordered.push(draw);
        }
        // Each shape or bitmap slot draws by filter, then additive before the other blend modes.
        ordered.sort_by_key(|(stamp, _)| draw_order(stamp));
    }
    let mut coverage = RasterBounds::default();
    for (stamp, selection) in traversal.chain(ordered) {
        check_cancel(cancel)?;
        if !stamp.center.iter().chain(&stamp.size).chain([&stamp.rotation, &stamp.variation]).all(|value| value.is_finite()) {
            return Err("pattern parameters must be finite".into());
        }

        let is_bitmap = (256..256 + crate::MAX_IMAGE_INPUTS as i32).contains(&stamp.pattern);
        let bitmap_input = if is_bitmap {
            let index = (stamp.pattern - 256) as usize + 1;
            let input =
                context.input(index).map(MaterialInput::Host).or_else(|| device_inputs.get(index).copied().flatten().map(MaterialInput::Device));
            input.filter(|input| input.kind() == kind).map(|input| (index, input))
        } else {
            None
        };
        if bitmap_input.is_some() && !matches!(stamp.filtering, 0..=2) {
            return Err(format!("unsupported pattern imagefiltering {}", stamp.filtering));
        }

        // Check the original center before wrapping can move it back inside the tiling region.
        if (cull_outside && !tile_region.contains(stamp.center)) || stamp.size.iter().any(|size| size.abs() < MIN_STAMP_SIZE) {
            continue;
        }

        if !matches!(stamp.blend, 0..=2) {
            return Err(format!("unsupported pattern blending mode {}", stamp.blend));
        }

        if !(2..=18).contains(&stamp.pattern) && !is_bitmap {
            return Err(format!("unsupported pattern {}", stamp.pattern));
        }

        let opacity = opacities.get(stamp.depth as usize).copied().ok_or("invalid pattern depth")?;
        if !opacity.is_finite() && !nonfinite_gray_opacity {
            return Err("pattern roughness overflowed its depth opacity".into());
        }

        let [red, green, blue, authored_alpha] = stamp.color.map(flush_subnormal);
        // Flush the stored alpha before a large tint could amplify a subnormal product.
        let alpha = flush_subnormal(authored_alpha * flush_subnormal(opacity));
        let channel_tint = [red * alpha, green * alpha, blue * alpha, alpha].map(flush_subnormal);
        let tinted_offset = matches!(stamp.pattern, 17 | 18);
        let sample_shape = shape::prepare(stamp.pattern, stamp.variation);

        let frame = Footprint::new(stamp)?;
        // The horizontal offset ramp still blends its variation at zero or undefined opacity.
        // Image stamps can affect the blend at zero opacity, and skip it at undefined opacity.
        if stamp.pattern != 17 && (authored_alpha.is_nan() || (authored_alpha == 0.0 && stamp.pattern < 256)) {
            continue;
        }
        let filtering = if stamp.filtering == 0 && bitmap_input.is_some_and(|(index, _)| base_level_only.get(index) == Some(&true)) {
            1
        } else {
            stamp.filtering
        };
        let mut texture = if is_bitmap {
            let Some((index, input)) = bitmap_input else { continue };
            if plan.is_some() {
                None
            } else {
                let format = context.input_formats.get(index).copied().unwrap_or_else(|| stored_format(input));
                let input = match input {
                    MaterialInput::Host(image) => image,
                    MaterialInput::Device(image) => inputs.read_device(image, "pattern input could not be read")?,
                };
                let gradients = frame.gradients(pixel_size, stamp.size);
                Some(bitmap::Sampler::new(input, index, format, filtering, gradients))
            }
        } else {
            None
        };
        let radius = frame.radius;
        let center = tile_region.copy_origin(stamp.center, axes);
        let repeats = tile_region.repeats(&render_region, center, radius, axes)?;
        let copies = repeats[0].count.checked_mul(repeats[1].count).ok_or("pattern repetition exceeds its budget")?;
        let end = selection.end.min(copies);
        let selected = end.saturating_sub(selection.start);
        if selected == 0 {
            continue;
        }
        // A streamed draw has already paid for its visit and is submitted exactly once.
        // Additional tile copies debit the same allowance across every chunk.
        let charged = if work.streaming { selected - 1 } else { selected };
        work.copies_left = work.copies_left.checked_sub(charged).ok_or("pattern repetition exceeds its budget")?;
        let columns = repeats[0].centers();
        let mut copy = 0_u64;
        'rows: for y_center in repeats[1].centers() {
            for x_center in columns.clone() {
                if copy == end {
                    break 'rows;
                }
                copy += 1;
                if copy <= selection.start {
                    continue;
                }
                let center = [x_center, y_center];
                let bounds = render_region.bounds(center, radius, [width, height]);
                let [[left, right], [top, bottom]] = bounds;
                if left >= right || top >= bottom {
                    continue;
                }

                let planes = PixelPlanes::new(&frame, &render_region, center, stamp.size, [width, height]);
                let samples = coverage.prepare(bounds, planes.as_ref());

                // Bound the edge searches and strip setup even for copies with no covered samples
                work.charge_samples(samples.max(u64::from((right - left).max(bottom - top))))?;
                if samples == 0 {
                    continue;
                }

                if let Some(sampler) = &mut texture {
                    sampler.start_copy();
                }
                if let Some(plan) = &mut plan {
                    let planes = match &planes {
                        Some(planes) => StampCoordinates::Planes(planes),
                        None => StampCoordinates::Footprint { frame: &frame, region: &render_region, center },
                    };
                    if !channel_tint.iter().all(|value| value.is_finite()) {
                        return Err("unsupported device tint".into());
                    }

                    plan.add(&coverage, planes, stamp, channel_tint, filtering).ok_or("unsupported device stamp parameters")?;
                    continue;
                }

                let [top, bottom] = coverage.rect[1];
                let paint_row = |(offset, pixels): (usize, &mut [f32]),
                                 mut bitmap: Option<(&mut bitmap::Sampler<'_>, &mut bitmap::Mipmaps)>|
                 -> Result<(), String> {
                    check_cancel(cancel)?;
                    let y = top + offset as u32;
                    let [left, right] = coverage.columns(y / TILE_SIDE);
                    let row = planes.as_ref().map(|planes| planes.row(y));
                    let span = &mut pixels[left as usize * channels..right as usize * channels];
                    for (x, target) in (left..right).zip(span.chunks_exact_mut(channels)) {
                        let local = if let Some(row) = &row {
                            row(x)
                        } else {
                            let point = render_region.point([x, y], [width, height]);
                            frame.local(point, center, stamp.size)
                        };
                        let Some(local) = local else { continue };

                        let (foreground, stamp_alpha) = if let Some((sampler, levels)) = bitmap.as_mut() {
                            let sample = sampler.sample(local, [x, y], planes.as_ref(), levels)?.map(flush_subnormal);
                            if kind == Kind::Gray {
                                // Store coverage before tinting. Its zero then takes the sign of the opacity.
                                let coverage = (sample[0] - 1.0) + 1.0;
                                ([coverage * alpha; 4], 1.0)
                            } else {
                                let coverage = sample[3] * alpha;
                                let image_alpha = if stamp.premultiplied { 1.0 } else { 1.0 - (1.0 - sample[3]) };
                                let mut color = std::array::from_fn(|i| flush_subnormal(sample[i] * image_alpha) * channel_tint[i]);
                                color[3] = coverage;
                                (color, coverage)
                            }
                        } else {
                            let Some((coverage, offset)) = sample_shape(local[0], local[1])? else { continue };
                            let coverage = flush_subnormal(coverage);
                            let offset = flush_subnormal(offset);
                            let color = channel_tint.map(|tint| if tinted_offset { coverage.mul_add(tint, offset) } else { coverage * tint });
                            (color, color[3])
                        };

                        let stamp_alpha = flush_subnormal(stamp_alpha);
                        for (channel, target) in target.iter_mut().enumerate() {
                            let value = flush_subnormal(foreground[channel]);
                            let background = flush_subnormal(*target);
                            *target = flush_subnormal(match (kind, stamp.blend) {
                                (Kind::Color, _) => blend::color(background, value, stamp_alpha, stamp.blend, channel),
                                (Kind::Gray, 1 | 2) => background.max(value),
                                (Kind::Gray, _) if value == 0.0 => background,
                                (Kind::Gray, _) => background + value,
                            });
                            if !target.is_finite() {
                                let undefined_channel = target.is_nan()
                                    && (authored_alpha.is_nan() || background.is_nan() || (kind == Kind::Color && stamp.color[channel].is_nan()));
                                if !nonfinite_gray_opacity && !undefined_channel {
                                    return Err("pattern accumulation overflowed".into());
                                }
                                // Each stamp reads the preceding stored result. Only the completed blend saturates.
                                *target = if target.is_nan() { f32::from_bits(0x7fff_ffff) } else { target.clamp(f32::MIN, f32::MAX) };
                            }
                        }
                    }
                    Ok(())
                };
                let stride = width as usize * channels;
                let pixels = pixels.as_deref_mut().ok_or("missing pattern background")?;
                let rows = &mut pixels[top as usize * stride..bottom as usize * stride];
                // A stamp blends into independent rows, but overlapping stamps must finish in order.
                // Bitmap sampling also updates a per-copy sampler and its shared mip cache.
                const PARALLEL_SAMPLES: u64 = 64 * 1024;
                if texture.is_none() && samples >= PARALLEL_SAMPLES {
                    rows.par_chunks_mut(stride).enumerate().try_for_each(|row| paint_row(row, None))?;
                } else {
                    for row in rows.chunks_mut(stride).enumerate() {
                        paint_row(row, texture.as_mut().map(|sampler| (sampler, &mut work.mipmaps)))?;
                    }
                }
            }
        }
    }

    data.map(|data| {
        Image::from_data(width, height, kind, data, &Limits::default())
            .map(|image| image.with_integer_sampling(integer_sampling))
            .map_err(|e| e.to_string())
    })
    .transpose()
}

fn stored_format(input: MaterialInput<'_>) -> OutputFormat {
    match input {
        MaterialInput::Device(image) => image.format,
        MaterialInput::Host(image) if image.integer_sampling() => OutputFormat::U16,
        MaterialInput::Host(_) => OutputFormat::F32,
    }
}

pub(super) fn roughness(context: &CookContext) -> f32 {
    context.value("roughness").and_then(Value::as_f32).unwrap_or(0.0)
}

pub(super) fn depth_opacities(roughness: f32, max_depth: u32, opacity: f32) -> Result<Vec<f32>, String> {
    if !roughness.is_finite() || roughness < 0.0 {
        return Err("pattern roughness must be finite and nonnegative".into());
    }

    let count = usize::try_from(max_depth).ok().and_then(|depth| depth.checked_add(1)).ok_or("pattern depth exceeds the address space")?;
    let mut weights = Vec::new();
    weights.try_reserve_exact(count).map_err(|e| e.to_string())?;
    // A zero roughness gives every visited depth the full opacity.
    if roughness == 0.0 {
        weights.resize(count, opacity);
        return Ok(weights);
    }

    // Round the geometric endpoint before subtracting it, particularly near unit roughness.
    let first_weight = if roughness == 1.0 {
        1.0 / count as f32
    } else {
        let endpoint = roughness.powf(count as f32);
        (1.0 - roughness) / (1.0 - endpoint)
    };

    // Each child inherits its parent's stored opacity, including the global multiplier.
    weights.extend(std::iter::successors(Some(first_weight * opacity), |parent| Some(parent * roughness)).take(count));
    Ok(weights)
}

#[cfg(test)]
mod tests {
    use super::RasterWork;

    #[test]
    fn increasing_resolution_preserves_allowed_stamp_coverage() {
        for (width, height) in [(2048, 2048), (4096, 4096), (8192, 2048)] {
            let area = u64::from(width) * u64::from(height);
            let mut work = RasterWork::new(width, height);
            // The same pattern can visit overlapping stamp bounds many times at either resolution
            for _ in 0..32 {
                work.charge_samples(area).unwrap();
            }
            assert!(work.charge_samples(128 * area).is_err());
        }
    }
}
