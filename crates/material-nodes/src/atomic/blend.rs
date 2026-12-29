use super::ATOMIC;
use super::input_resize::{InputResize, converted_color, resized_input};
use crate::ops;
use crate::ops::{BLEND_MODES, SWITCH_BLEND_MODE};
use crate::{CookContext, CookResult, NodeDefinition, node};
use craft_material_document::OutputFormat;
use craft_texture::{Image, Kind, StoredSamples};

pub(super) fn definition() -> NodeDefinition {
    node("blend", "Blend", ATOMIC)
        .desc("Blends a foreground over a background with a blending mode, weighted by opacity and an optional mask.")
        .atomic()
        .any_in("foreground", "Foreground")
        .any_in("background", "Background")
        .primary_input("background")
        .gray_in("mask", "Opacity")
        .float("opacity", "Opacity", 1.0, 0.0, 1.0)
        .choice("mode", "Blending mode", BLEND_MODES, 0)
        .boolean("alpha", "Alpha blending", true)
        .choice("color_blending", "Alpha interpretation", &["Source alpha", "Ignore alpha", "Straight", "Premultiplied"], 0)
        .text("crop_shape", "Crop shape", "")
        .float4("crop", "Cropping area", FULL_AREA, 0.0, 1.0)
        .any_out()
        .cook(blend)
}

/// Left, right, top and bottom edges of the whole image in normalized coordinates.
const FULL_AREA: [f32; 4] = [0.0, 1.0, 0.0, 1.0];

/// The cropping area when the blend needs one: a rectangle that restricts it to part of the image, or the bounds of
/// an ellipse. It is `None` when `crop_shape` is `disabled`, and `Some` for a shape [`blend_with_opacity`] refuses.
/// Fast paths that forward or reduce an input apply only without one.
pub fn blend_crop(params: &std::collections::BTreeMap<String, craft_material_document::Value>) -> Option<[f32; 4]> {
    let shape = match params.get("crop_shape") {
        Some(craft_material_document::Value::Text(shape)) => shape.as_str(),
        _ => "",
    };
    if shape == "disabled" {
        return None;
    }

    let area = params.get("crop").and_then(craft_material_document::Value::as_vec4).unwrap_or(FULL_AREA);
    // Nonrectangular areas and invalid shapes must reach the full cook, even
    // when their bounding rectangle covers every pixel.
    if !matches!(shape, "" | "rectangle") {
        return Some(area);
    }

    let [left, right, top, bottom] = area;
    let unrestricted = |start: f32, end: f32| start > end || (start <= 0.0 && end >= 1.0);
    (!(unrestricted(left, right) && unrestricted(top, bottom))).then_some(area)
}

/// The texture a fully weighted, unmasked Blend selects before size or depth conversion.
pub fn blend_selected_input(context: &CookContext) -> Option<usize> {
    let mode = context.i("mode");
    let opacity = context.f("opacity");
    if context.input(2).is_some() || !(0..=8).contains(&mode) || blend_crop(context.params).is_some() {
        return None;
    }

    if opacity <= 0.0 {
        Some(1)
    } else if opacity >= 1.0 && (mode == SWITCH_BLEND_MODE || (mode == 0 && context.input(0).is_some_and(Image::is_gray))) {
        Some(0)
    } else {
        None
    }
}

fn selected_float_color(context: &CookContext, port: usize, dynamic_opacity: bool) -> Option<Image> {
    let image = context.input(port)?;
    let source = context.input_formats.get(port).copied().unwrap_or(if image.integer_sampling() { OutputFormat::U16 } else { OutputFormat::F32 });
    if image.is_gray()
        || (image.width(), image.height()) != (context.w, context.h)
        || !matches!(source, OutputFormat::F16 | OutputFormat::F32)
        || !matches!(context.format, OutputFormat::F16 | OutputFormat::F32)
    {
        return None;
    }
    // Fixed opacity can forward the selected texture. A bound opacity still runs the color conversion at either endpoint.
    Some(if source == context.format && !dynamic_opacity {
        image.clone()
    } else {
        image.map(Kind::Color, |pixel| converted_color(pixel.map(crate::function::flush_subnormal)))
    })
}

fn blend(context: &CookContext) -> CookResult {
    blend_with_opacity(context, false)
}

/// Cook with the resolved opacity and whether its expression reads an exposed graph parameter. A `crop_shape` other
/// than an empty string, `rectangle`, `ellipse` or `disabled` is an error.
pub fn blend_with_opacity(context: &CookContext, dynamic_opacity: bool) -> CookResult {
    let ellipse = match context.text("crop_shape") {
        "" | "rectangle" | "disabled" => false,
        "ellipse" => true,
        other => return Err(format!("Unsupported crop shape {other}")),
    };
    let (mode, opacity) = (context.i("mode"), context.f("opacity"));

    // Bound computed opacity to the mode's range before applying the mask
    let opacity = if (0..=8).contains(&mode) { opacity.clamp(0.0, 1.0) } else { opacity };
    let selected = blend_selected_input(context);
    if mode == SWITCH_BLEND_MODE
        && let Some(image) = selected.and_then(|port| selected_float_color(context, port, dynamic_opacity))
    {
        return Ok(vec![image]);
    }

    if mode == SWITCH_BLEND_MODE
        && let Some(slot) = selected
        && matches!(context.format, OutputFormat::Inherit | OutputFormat::U8 | OutputFormat::U16)
        && context.inputs.iter().take(2).flatten().all(|image| {
            // In this domain the zero-weight input cannot introduce NaN or a signed zero
            image.is_gray()
                && image.integer_sampling()
                && match image.stored_samples() {
                    StoredSamples::U8(_) | StoredSamples::U16(_) => true,
                    _ => image.data().iter().all(|value| value.to_bits() <= 1.0_f32.to_bits()),
                }
        })
        && let Some(image) = resized_input(context, slot, InputResize::Copy)
    {
        return Ok(vec![image]);
    }

    let copies_foreground = selected == Some(0);
    let foreground = resized_input(context, 0, if copies_foreground { InputResize::Copy } else { InputResize::Filter });
    let background = resized_input(context, 1, if opacity == 0.0 { InputResize::Copy } else { InputResize::Filter });
    let crop = blend_crop(context.params);

    // Outside a crop without a background the result is transparent, which only a color image can hold
    let transparent_outside = crop.is_some() && background.is_none();
    let kind = if transparent_outside || [&foreground, &background].iter().any(|i| i.as_ref().is_some_and(|i| !i.is_gray())) {
        Kind::Color
    } else {
        Kind::Gray
    };

    // Clamped reads broadcast a single pixel for a missing input
    let foreground = foreground.unwrap_or_else(|| Image::filled(1, 1, kind, [0.0, 0.0, 0.0, 0.0]));
    let connected_background = background.is_some();
    let background = background.unwrap_or_else(|| Image::filled(1, 1, kind, [0.0, 0.0, 0.0, 1.0]));
    let mask = resized_input(context, 2, InputResize::Filter).map(|m| m.to_gray());
    let color_blending = context.i("color_blending");
    let blend_alpha = context.b("alpha") && !foreground.is_gray();
    let clamp = matches!(
        context.format,
        craft_material_document::OutputFormat::U8 | craft_material_document::OutputFormat::U16 | craft_material_document::OutputFormat::Inherit
    );
    let (w, h) = (context.w as f32, context.h as f32);
    Ok(vec![Image::generate(context.w, context.h, kind, |x, y| {
        // Outside the cropping area the background passes as if the foreground had no weight
        let inside = crop.is_none_or(|[left, right, top, bottom]| {
            let (u, v) = ((x as f32 + 0.5) / w, (y as f32 + 0.5) / h);
            if ellipse {
                axis_offset(u, left, right).powi(2) + axis_offset(v, top, bottom).powi(2) <= 1.0
            } else {
                within(u, left, right) && within(v, top, bottom)
            }
        });
        let (x, y) = (x as i64, y as i64);
        if !inside {
            return if connected_background { background.get(x, y, false) } else { [0.0; 4] };
        }

        let m = mask.as_ref().map_or(1.0, |m| m.get_gray(x, y, false));

        // These modes read the mask through its transparency before applying global opacity
        let m = if ((0..=2).contains(&mode) && color_blending == 0) || matches!(mode, 3 | 7 | 8) || (matches!(mode, 4..=6) && color_blending != 2) {
            1.0 - (1.0 - m)
        } else {
            m
        };
        ops::blend_px(mode, background.get(x, y, false), foreground.get(x, y, false), opacity * m, color_blending, blend_alpha, clamp)
    })])
}

/// Whether a pixel center lies in `[start, end)`. Reversed edges leave that axis unrestricted.
fn within(position: f32, start: f32, end: f32) -> bool {
    start > end || (start..end).contains(&position)
}

/// The distance of a pixel center from the middle of `[start, end]`, in half lengths of that interval. Reversed edges
/// use the whole axis, and equal edges contain no pixel.
fn axis_offset(position: f32, start: f32, end: f32) -> f32 {
    let (start, end) = if start > end { (0.0, 1.0) } else { (start, end) };
    if start == end { f32::INFINITY } else { (2.0 * position - start - end) / (end - start) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve_params;
    use craft_material_document::{OutputFormat, Value};
    use std::collections::BTreeMap;

    #[test]
    fn switch_endpoints_copy_signed_zero_at_the_selected_color_precision() {
        use OutputFormat::{F16, F32};
        let small = -2.0_f32.powi(-27);
        let pixels = [[0.5, -0.0, -0.25, -0.0], [-0.0, -0.5, -0.25, 0.5], [small, 0.5, 0.25, -0.0]];
        let field = Image::generate(3, 1, Kind::Color, |x, _| pixels[x as usize]);
        let other = Image::filled(3, 1, Kind::Color, [-0.5, -1.0, 1.0, 0.5]);
        for (source, target) in [(F32, F32), (F16, F32), (F32, F16), (F16, F16)] {
            let selected = crate::output_precision::apply(field.clone(), source);
            for (slot, opacity) in [(0, 1.0), (1, 0.0)] {
                let mut inputs = [Some(other.clone()), Some(other.clone()), None];
                inputs[slot] = Some(selected.clone());
                let mut formats = [F32; 3];
                formats[slot] = source;
                let params =
                    resolve_params(&definition(), &BTreeMap::from([("mode".into(), Value::Enum(7)), ("opacity".into(), Value::Float(opacity))]));
                let vars = BTreeMap::new();
                let context = CookContext {
                    w: 3,
                    h: 1,
                    seed: 0,
                    tile: true,
                    input_formats: &formats,
                    format: target,
                    inputs: &inputs,
                    params: &params,
                    resource: &|_| None,
                    vars: &vars,
                };
                let result = crate::output_precision::apply(blend(&context).unwrap().remove(0), target);
                let same = source == target;
                let zero = if same { -0.0_f32 } else { 0.0 };
                let tiny = match (source, target) {
                    (F32, F32) => small,
                    (F16, F32) => 0.0,
                    _ => -0.0,
                };
                for (i, expected) in [[0.5, zero, -0.25, zero], pixels[1], [tiny, 0.5, 0.25, zero]].into_iter().enumerate() {
                    assert_eq!(
                        result.get(i as i64, 0, false).map(f32::to_bits),
                        expected.map(f32::to_bits),
                        "{source:?} to {target:?}, input {slot}, pixel {i}"
                    );
                }
            }
        }
    }

    #[test]
    fn switch_converts_subnormal_inputs_at_the_color_operation() {
        let background = [0x0000_0000, 0xbfd3_82af, 0xbf69_87c4, 0x3f80_0000].map(f32::from_bits);
        for (opacity, target, bits, expected) in [
            (1.0, OutputFormat::F16, [0xb180_0000, 0x3f80_0000, 0x8000_0001, 0x3b03_86a1], [0x8000_0000, 0x3f80_0000, 0, 0x3b03_8000]),
            (0.6137, OutputFormat::F32, [0x8000_0001, 0x3b03_86a1, 0xbf69_87c4, 0x8000_0000], [0, 0xbf23_1903, 0xbf69_87c4, 0x3ec5_c91e]),
        ] {
            let inputs = [Some(Image::filled(1, 1, Kind::Color, bits.map(f32::from_bits))), Some(Image::filled(1, 1, Kind::Color, background)), None];
            let params = resolve_params(&definition(), &BTreeMap::from([("mode".into(), Value::Enum(7)), ("opacity".into(), Value::Float(opacity))]));
            let vars = BTreeMap::new();
            let context = CookContext {
                w: 1,
                h: 1,
                seed: 0,
                tile: true,
                input_formats: &[OutputFormat::F32; 3],
                format: target,
                inputs: &inputs,
                params: &params,
                resource: &|_| None,
                vars: &vars,
            };
            let result = crate::output_precision::apply(blend(&context).unwrap().remove(0), target);
            assert_eq!(result.get(0, 0, false).map(f32::to_bits), expected, "opacity {opacity}, {target:?}");
        }
    }

    #[test]
    fn add_sub_limits_global_opacity_before_blending() {
        let mut inputs = [
            Some(Image::gray(2, 1, |x, _| if x == 0 { 35_122.0 / 65_535.0 } else { 32_767.0 / 65_535.0 })),
            Some(Image::gray(2, 1, |_, _| 32_767.0 / 65_535.0)),
            None,
        ];
        let vars = BTreeMap::new();
        for (opacity, masked, expected) in
            [(6.000_000_5, false, [37_476, 32_766]), (-0.5, false, [32_767, 32_767]), (6.000_000_5, true, [34_115, 32_767])]
        {
            inputs[2] = masked.then(|| Image::gray(2, 1, |x, _| if x == 0 { 73.0 / 255.0 } else { 126.0 / 255.0 }));
            let params = resolve_params(&definition(), &BTreeMap::from([("mode".into(), Value::Enum(4)), ("opacity".into(), Value::Float(opacity))]));
            let context = CookContext {
                w: 2,
                h: 1,
                seed: 0,
                tile: true,
                input_formats: &[OutputFormat::U16, OutputFormat::U16, OutputFormat::F32],
                format: OutputFormat::U16,
                inputs: &inputs,
                params: &params,
                resource: &|_| None,
                vars: &vars,
            };
            let image = crate::output_precision::apply(blend(&context).unwrap().remove(0), OutputFormat::U16);
            assert_eq!([0, 1].map(|x| (image.get_gray(x, 0, false) * 65_535.0).round() as u16), expected);
        }
    }

    #[test]
    fn blend_resizes_connected_images_through_stored_levels() {
        for (port, source, format, expected) in [
            (0, OutputFormat::U16, OutputFormat::U16, [26_112.0 / 65_535.0, 42_495.0 / 65_535.0]),
            (1, OutputFormat::U16, OutputFormat::F16, [0.3984375, f32::from_bits(0x3f25e000)]),
            (2, OutputFormat::F32, OutputFormat::U8, [102.0 / 255.0, 165.0 / 255.0]),
        ] {
            let mut inputs = [Some(Image::filled(16, 16, Kind::Gray, [1.0; 4])), Some(Image::filled(16, 16, Kind::Gray, [0.0; 4])), None];
            let field = Image::gray(2, 2, |x, y| [0.0, 0.25, 0.75, 1.0][(2 * y + x) as usize]);
            inputs[port] = Some(crate::output_precision::apply(field, source));
            let params = resolve_params(&definition(), &BTreeMap::from([("opacity".into(), Value::Float(if port == 1 { 0.0 } else { 1.0 }))]));
            let vars = BTreeMap::new();
            let context = CookContext {
                w: 16,
                h: 16,
                seed: 317,
                tile: true,
                input_formats: &[source; 3],
                format,
                inputs: &inputs,
                params: &params,
                resource: &|_| None,
                vars: &vars,
            };
            let result = crate::output_precision::apply(blend(&context).unwrap().remove(0), format);
            assert_eq!([result.get(2, 7, false)[0], result.get(6, 12, false)[0]], expected, "input {port}");
        }
    }

    #[test]
    fn blend_rounds_mask_color_and_coverage_independently() {
        let foreground = [116.0, 38.0, 60.0, 36.0].map(|v| v / 255.0);
        let background = [158.0, 163.0, 10.0, 68.0].map(|v| v / 255.0);
        let mask = 44.0 / 255.0;
        for (mode, interpretation, opacity, alpha, hdr, expected) in [
            (0, 0, 1.0, true, false, [0x3f1d97ad, 0x3f209511, 0x3d343117, 0x3e91adfe]),
            (0, 0, 0.07, true, false, [0x3f1e8c37, 0x3f236cdd, 0x3d21ff39, 0x3e892c70]),
            (0, 0, 0.3, false, false, [0x3f1e4fbd, 0x3f22b8df, 0x3d267f2b, 0x3e888889]),
            (0, 0, 0.3, true, true, [0x3f514e8e, 0x3f4b8353, 0xbf55520b, 0xbdcc9712]),
            (3, 0, 0.6875, true, false, [0x3f1d2bec, 0x3f214e9d, 0x3d1e9201, 0x3e8ed249]),
            (3, 1, 0.6875, true, false, [0x3f145cda, 0x3f131eb2, 0x3d120e5e, 0x3e8ed249]),
            (3, 3, 0.6875, true, false, [0x3f1d2bec, 0x3f214e9d, 0x3d1e9201, 0x3e8ed249]),
            (7, 0, 0.6137, true, false, [0x3f1a2797, 0x3f1659c4, 0x3d75aca1, 0x3e81bac6]),
            (8, 0, 0.6137, true, false, [0x3f21760a, 0x3f319bf2, 0x3d286e88, 0x3e8e257d]),
            (8, 1, 0.6137, false, false, [0x3f32bf2c, 0x3f834be5, 0x3d57e86e, 0x3e888889]),
        ] {
            let level = |v: f32| if hdr { v * 3.0 - 1.0 } else { v };
            let inputs = [
                Some(Image::filled(1, 1, Kind::Color, foreground.map(level))),
                Some(Image::filled(1, 1, Kind::Color, background.map(level))),
                Some(Image::gray(1, 1, |_, _| level(mask))),
            ];
            let vars = BTreeMap::new();
            let params = resolve_params(
                &definition(),
                &BTreeMap::from([
                    ("mode".into(), Value::Enum(mode)),
                    ("color_blending".into(), Value::Enum(interpretation)),
                    ("opacity".into(), Value::Float(opacity)),
                    ("alpha".into(), Value::Bool(alpha)),
                ]),
            );
            let context = CookContext {
                input_formats: &[],
                format: OutputFormat::F32,
                w: 1,
                h: 1,
                seed: 0,
                tile: true,
                inputs: &inputs,
                params: &params,
                resource: &|_| None,
                vars: &vars,
            };
            let result = blend(&context).unwrap();
            assert_eq!(result[0].get(0, 0, false).map(f32::to_bits), expected, "mode {mode}, interpretation {interpretation}, opacity {opacity}");
        }
    }

    fn cropped(mode: u32, crop: [f32; 4], background: Option<Image>) -> Image {
        cropped_over(Image::filled(4, 4, Kind::Color, [0.5, 0.5, 0.5, 1.0]), mode, crop, background)
    }

    fn cropped_over(foreground: Image, mode: u32, crop: [f32; 4], background: Option<Image>) -> Image {
        let inputs = [Some(foreground), background, None];
        let params = resolve_params(&definition(), &BTreeMap::from([("mode".into(), Value::Enum(mode)), ("crop".into(), Value::Float4(crop))]));
        let vars = BTreeMap::new();
        let context = CookContext {
            input_formats: &[],
            format: OutputFormat::F32,
            w: 4,
            h: 4,
            seed: 0,
            tile: true,
            inputs: &inputs,
            params: &params,
            resource: &|_| None,
            vars: &vars,
        };
        blend(&context).unwrap().remove(0)
    }

    #[test]
    fn a_cropping_area_blends_inside_and_keeps_the_background_outside() {
        let background = || Some(Image::filled(4, 4, Kind::Color, [0.8, 0.8, 0.8, 1.0]));

        // Multiply, and Switch at full weight, which otherwise forwards the foreground
        for mode in [3, SWITCH_BLEND_MODE as u32] {
            let image = cropped(mode, [0.0, 0.5, 0.0, 0.5], background());
            let outside = background().unwrap().get(3, 3, false);

            assert_ne!(image.get(0, 0, false), outside, "mode {mode}: the top-left quarter blends");
            for (x, y) in [(2, 0), (0, 2), (3, 3)] {
                assert_eq!(image.get(x, y, false), outside, "mode {mode}: ({x}, {y}) is outside");
            }
        }

        // Reversed left and right leave the horizontal axis unrestricted
        let image = cropped(3, [0.75, 0.25, 0.0, 0.5], background());

        assert_eq!(image.get(0, 0, false), image.get(3, 0, false));
        assert_ne!(image.get(3, 0, false), image.get(3, 3, false));

        // Without a background the area outside is transparent
        let image = cropped(0, [0.0, 0.5, 0.0, 1.0], None);

        assert!(image.get(0, 0, false)[3] > 0.0);
        assert_eq!(image.get(3, 0, false), [0.0; 4]);

        // A grayscale foreground still leaves the area outside transparent
        let image = cropped_over(Image::filled(4, 4, Kind::Gray, [0.5, 0.5, 0.5, 1.0]), 0, [0.0, 0.5, 0.0, 1.0], None);

        assert!(image.get(0, 0, false)[3] > 0.0);
        assert_eq!(image.get(3, 0, false), [0.0; 4]);
    }

    #[test]
    fn the_crop_shape_selects_an_ellipse_no_area_or_an_error() {
        let foreground = Image::filled(4, 4, Kind::Color, [0.5, 0.5, 0.5, 1.0]);
        let background = Image::filled(4, 4, Kind::Color, [0.8, 0.8, 0.8, 1.0]);
        let inputs = [Some(foreground.clone()), Some(background.clone()), None];
        let vars = BTreeMap::new();
        // Switch at full weight forwards the foreground when nothing restricts it
        let cook = |shape: &str, crop: [f32; 4]| {
            let params = resolve_params(
                &definition(),
                &BTreeMap::from([
                    ("mode".into(), Value::Enum(SWITCH_BLEND_MODE as u32)),
                    ("crop".into(), Value::Float4(crop)),
                    ("crop_shape".into(), Value::Text(shape.into())),
                ]),
            );
            let context = CookContext {
                input_formats: &[],
                format: OutputFormat::F32,
                w: 4,
                h: 4,
                seed: 0,
                tile: true,
                inputs: &inputs,
                params: &params,
                resource: &|_| None,
                vars: &vars,
            };
            assert_eq!(blend_selected_input(&context).is_none(), blend_crop(&params).is_some());
            blend(&context).map(|mut images| images.remove(0))
        };
        let blended = |image: &Image, x, y| image.get(x, y, false) == foreground.get(x, y, false);

        // The ellipse leaves out the corners of its bounds, also when they are the whole image
        for area in [FULL_AREA, [0.75, 0.25, 0.8, 0.2]] {
            let round = cook("ellipse", area).unwrap();
            assert!(blended(&round, 1, 1) && blended(&round, 2, 0));
            assert_eq!(round.get(0, 0, false), background.get(0, 0, false));
            assert_eq!(round.get(3, 3, false), background.get(3, 3, false));
        }
        // Its rectangle would include the two corners, and the ellipse of the whole image the first of them
        let small = cook("ellipse", [0.3, 1.0, 0.3, 1.0]).unwrap();
        assert!([(2, 2), (1, 2), (3, 3)].iter().all(|&(x, y)| blended(&small, x, y)));
        assert!([(1, 1), (3, 1), (0, 2)].iter().all(|&(x, y)| small.get(x, y, false) == background.get(x, y, false)));
        assert_eq!(cook("ellipse", [0.5, 0.5, 0.0, 1.0]).unwrap().data(), background.data(), "an ellipse without a width is empty");

        let quarter = [0.0, 0.5, 0.0, 0.5];
        assert_eq!(cook("disabled", quarter).unwrap().data(), foreground.data());
        assert_eq!(cook("rectangle", quarter).unwrap().data(), cook("", quarter).unwrap().data());
        assert!(cook("star", FULL_AREA).is_err());
    }

    #[test]
    fn unrestricted_blend_axes_preserve_grayscale_without_a_background() {
        let gray = || Image::filled(4, 4, Kind::Gray, [0.5, 0.5, 0.5, 1.0]);
        let full = cropped_over(gray(), 0, FULL_AREA, None);

        for area in [[0.75, 0.25, 0.8, 0.2], [0.75, 0.25, 0.0, 1.0], [0.0, 1.0, 0.8, 0.2]] {
            let image = cropped_over(gray(), 0, area, None);

            assert!(image.is_gray(), "no transparent pixels are needed for {area:?}");
            assert_eq!(image.data(), full.data());
        }

        let empty = cropped_over(gray(), 0, [0.5, 0.5, 0.0, 1.0], None);

        assert_eq!(empty.get(0, 0, false), [0.0; 4], "equal edges still select an empty interval");
    }

    #[test]
    fn a_cropping_area_returns_the_background_bits_outside() {
        // Straight alpha would multiply and divide these by the small alpha and change the last bit
        let pixel = [0.003, 0.003, 0.003, 0.007];
        let image = cropped(3, [0.0, 0.5, 0.0, 0.5], Some(Image::filled(4, 4, Kind::Color, pixel)));

        assert_eq!(image.get(3, 3, false).map(f32::to_bits), pixel.map(f32::to_bits));
    }
}
