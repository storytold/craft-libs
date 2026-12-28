use super::{ATOMIC, box_filter, direction, input_resize};
use crate::{CookContext, CookResult, NodeDefinition, node};
use craft_material_document::Value;
use craft_texture::Image;

pub(super) fn definition() -> NodeDefinition {
    node("directional_blur", "Directional blur", ATOMIC)
        .desc("Blurs along one direction.")
        .atomic()
        .any_in("input", "Input")
        .float("intensity", "Intensity", 10.0, 0.0, 64.0)
        .slider_range(0.0, 20.0)
        .angle("angle", "Angle", 0.0)
        .any_out()
        .cook(directional_blur)
}

fn directional_blur(context: &CookContext) -> CookResult {
    directional_blur_with(context, &mut |_, _, _| Ok(None))
}

/// Evaluate a directional blur. `dispatch` can supply the image of a long blur along one axis from a device, and the
/// CPU draws it when it returns `None`.
pub fn directional_blur_with(context: &CookContext, dispatch: &mut super::BlurDispatch<'_>) -> CookResult {
    let angle = context.f("angle");
    let intensity = context.f("intensity");
    let (input, source_format) = input_resize::blur_input(context, intensity);
    let ([extent_x, extent_y], stretched) = extents(context);
    if extent_x == 0.0 && extent_y == 0.0 {
        return Ok(vec![input]);
    }

    let tile = context.tiling_axes();
    let Some((radians, sine, cosine)) = projected_direction(angle) else {
        return Err("directional blur angle exceeds the finite radian range".into());
    };
    if let Some((horizontal, reach)) = projected_axis(angle, [extent_x, extent_y], sine, cosine) {
        if reach == 0.0 {
            return Ok(vec![input]);
        }
        if reach > 2.0 {
            let pass = super::BlurAxis { reach, horizontal, tile: tile[usize::from(!horizontal)] };
            if let Some(image) = dispatch(&input, &[pass], context.format)? {
                return Ok(vec![image]);
            }

            return Ok(vec![box_filter::axis(&input, reach, horizontal, tile[usize::from(!horizontal)], source_format, context.format)]);
        }
        let step = axial_step(horizontal, reach);
        return Ok(vec![box_filter::short_line(&input, reach, step, tile, source_format)]);
    }

    let (reach_x, reach_y) = (extent_x * cosine, extent_y * sine);
    let short_reach = reach_x.abs().max(reach_y.abs());
    if short_reach <= 1.0 {
        let Some(step) = oblique_step(context, if stretched { [reach_x, reach_y] } else { [cosine, sine] }) else { return Ok(vec![input]) };

        return Ok(vec![box_filter::short_line(&input, short_reach, step, tile, source_format)]);
    }
    if tile == [true; 2] && context.w == input.width() && context.h == input.height() {
        let (axis, slope) = shear(context, radians, [extent_x, extent_y], [reach_x, reach_y], stretched);
        if let Some(image) = box_filter::sheared(&input, axis.reach, axis.horizontal, slope, source_format, context.format) {
            return Ok(vec![image]);
        }
    }
    let (dx, dy) = direction(angle);
    // Image-space rotation follows increasing rows.
    let (dx, dy) = if stretched { (extent_x * dx, -extent_y * dy) } else { (dx, -dy) };
    let major = dx.abs().max(dy.abs());
    let reach = if stretched { major } else { extent_x * major };
    const MAX_HALF_SAMPLES: i32 = 512;
    let projected_radius = 0.5 + reach;
    let half_samples = (projected_radius + 0.5).floor().clamp(1.0, MAX_HALF_SAMPLES as f32) as i32;

    // Bound oblique sampling cost while preserving the extent of large kernels
    let step = ((projected_radius - 0.5) / half_samples as f32).max(1.0);
    let weight = step / (2.0 * projected_radius);
    let edge_weight = (0.5 - (half_samples as f32 - 0.5) * weight).max(0.0);
    let (inverse_width, inverse_height) = (1.0 / context.w as f32, 1.0 / context.h as f32);

    Ok(vec![Image::generate_uv(context.w, context.h, input.kind(), |u, v| {
        let mut pixel = [0.0; 4];
        for i in -half_samples..=half_samples {
            let sample_weight = if i.abs() == half_samples { edge_weight } else { weight };
            if sample_weight == 0.0 {
                continue;
            }

            let offset = i as f32 * step / major;
            let sample = input.sample_axes(u + dx * offset * inverse_width, v + dy * offset * inverse_height, tile);
            for channel in 0..4 {
                pixel[channel] += sample[channel] * sample_weight;
            }
        }
        pixel
    })])
}

fn projected_axis(angle: f32, [extent_x, extent_y]: [f32; 2], sine: f32, cosine: f32) -> Option<(bool, f32)> {
    let quarters = angle * 4.0;
    let cardinal = (quarters.fract() == 0.0).then_some(quarters % 2.0 == 0.0);

    // When one pixel extent vanishes before projection, the surviving axis sets the tap layout
    let axis = if extent_x == 0.0 {
        Some(false)
    } else if extent_y == 0.0 {
        Some(true)
    } else {
        cardinal
    };
    let horizontal = axis?;
    let projection = if cardinal == axis {
        // Rotated axial footprints project their reach one float below unity before normalization
        if angle == 0.0 { 1.0 } else { f32::from_bits(0x3f7f_ffff) }
    } else if horizontal {
        cosine.abs()
    } else {
        sine.abs()
    };
    let reach = (if horizontal { extent_x } else { extent_y }) * projection;
    Some((horizontal, reach))
}

fn axial_step(horizontal: bool, reach: f32) -> [f32; 2] {
    if !horizontal {
        [0.0, -1.0]
    } else if reach <= 1.0 {
        [-1.0, 0.0]
    } else {
        [1.0, 0.0]
    }
}

fn oblique_step(context: &CookContext<'_>, [sample_x, sample_y]: [f32; 2]) -> Option<[f32; 2]> {
    // Normalize the offsets in texture coordinates so the longer side keeps its texel scale
    let u = sample_x / context.w as f32;
    let v = sample_y / context.h as f32;

    // Tap order affects the fused sum. A rectangular image can change which UV axis dominates
    let dominant = if u.abs() > v.abs() { u } else { v };
    if dominant == 0.0 {
        return None;
    }

    let span = -dominant;
    Some([u / span, v / span])
}

pub(super) fn gpu_pass(context: &CookContext<'_>) -> Option<super::MaterialPass> {
    use super::MaterialPass;
    let size = [context.w, context.h];
    let tile = context.tiling_axes();
    let (extents @ [extent_x, extent_y], stretched) = extents(context);
    let angle = context.f("angle");
    if extents == [0.0; 2] {
        return Some(MaterialPass::Copy);
    }

    if !size.into_iter().all(u32::is_power_of_two) {
        return None;
    }

    let (radians, sine, cosine) = projected_direction(angle)?;
    let short = |reach: f32, step: [f32; 2]| {
        let offset = if reach > 1.0 { 2.0 - 1.0 / reach } else { 1.0 };
        let delta = std::array::from_fn(|i| step[i] * offset / size[i] as f32);
        let center = 0.5 / (0.5 + reach);
        MaterialPass::ShortBlur { delta, tile, center, edge: reach * center }
    };
    if let Some((horizontal, reach)) = projected_axis(angle, extents, sine, cosine) {
        if reach <= 2.0 {
            return Some(short(reach, axial_step(horizontal, reach)));
        }

        let dimension = usize::from(!horizontal);
        let axis = super::BlurAxis { reach, horizontal, tile: tile[dimension] };
        return axis.supports_normalized_window(size[dimension]).then_some(MaterialPass::AxisBlur { axis });
    }

    let [reach_x, reach_y] = [extent_x * cosine, extent_y * sine];
    let reach = reach_x.abs().max(reach_y.abs());
    if reach <= 1.0 {
        let step = oblique_step(context, if stretched { [reach_x, reach_y] } else { [cosine, sine] })?;
        return Some(short(reach, step));
    }

    if tile != [true; 2] {
        return None;
    }

    let (axis, slope) = shear(context, radians, extents, [reach_x, reach_y], stretched);
    let [length, across] = if axis.horizontal { size } else { [context.h, context.w] };
    let uv_slope = slope * (length as f32 / across as f32);
    (axis.reach + 0.5 <= length as f32 && uv_slope.is_finite()).then_some(MaterialPass::ShearedBlur { axis, uv_slope })
}

fn extents(context: &CookContext<'_>) -> ([f32; 2], bool) {
    const BASE_RESOLUTION: f32 = 256.0;
    let stretched = context.w != context.h && context.vars.get("$pixelratio").and_then(Value::as_i32) == Some(0);
    let extent = |side: u32| (context.f("intensity").max(0.0) * side as f32 / BASE_RESOLUTION - 0.5).max(0.0);
    let extents = if stretched { [context.w, context.h].map(extent) } else { [extent(context.w.min(context.h)); 2] };
    (extents, stretched)
}

fn projected_direction(angle: f32) -> Option<(f32, f32, f32)> {
    let radians = angle * std::f32::consts::TAU;
    radians.is_finite().then(|| {
        let sine = projected_sine(radians.abs()) * radians.signum();
        let cosine = projected_sine(radians.abs() + std::f32::consts::FRAC_PI_2);
        (radians, sine, cosine)
    })
}

fn shear(
    context: &CookContext<'_>,
    radians: f32,
    [extent_x, extent_y]: [f32; 2],
    [reach_x, reach_y]: [f32; 2],
    stretched: bool,
) -> (super::BlurAxis, f32) {
    // Select the dominant UV direction before reducing to stored texel coordinates
    let (line_y, line_x) = f64::from(radians).sin_cos();
    let horizontal = line_x.abs() * f64::from(extent_x) / f64::from(context.w) > line_y.abs() * f64::from(extent_y) / f64::from(context.h);
    let (across, along) = if horizontal { (reach_y, reach_x) } else { (reach_x, reach_y) };

    // An authored eighth turn has a unit slope even after radian conversion
    let slope = if !stretched && (context.f("angle") * 8.0).fract() == 0.0 { (line_y * line_x).signum() as f32 } else { across / along };
    (super::BlurAxis { reach: along.abs(), horizontal, tile: true }, slope)
}

/// The filter stores both direction components before deriving sample weights and coordinates.
fn projected_sine(radians: f32) -> f32 {
    use std::f64::consts::PI;

    const PI_HIGH: f32 = 3.140625;
    const PI_MIDDLE: f32 = (PI - PI_HIGH as f64) as f32;
    const PI_LOW: f32 = (PI - PI_HIGH as f64 - PI_MIDDLE as f64) as f32;

    // Large angles use a wide reduction before storing the direction component.
    if radians >= 10_000.0 {
        return f64::from(radians).sin() as f32;
    }
    let half_turns = (f64::from(radians) / PI).round_ties_even() as u32;
    // Each subtraction rounds separately. The last correction can distinguish angles
    // that would have the same single-precision remainder after one subtraction.
    let factor = -(half_turns as f32);
    let high = factor.mul_add(PI_HIGH, radians);
    let middle = factor.mul_add(PI_MIDDLE, high);
    let reduced = factor.mul_add(PI_LOW, middle);
    let x = if half_turns.is_multiple_of(2) { reduced } else { -reduced };
    let square = x * x;
    // Evaluate the odd sine series on the central half turn. Each product rounds before the next sum.
    let mut tail = -1.0 / 39_916_800.0;
    for coefficient in [1.0 / 362_880.0, -1.0 / 5_040.0, 1.0 / 120.0, -1.0 / 6.0] {
        tail = tail * square + coefficient;
    }
    x + (tail * square) * x
}
