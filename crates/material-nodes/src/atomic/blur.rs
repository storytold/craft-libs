use super::{ATOMIC, box_filter, input_resize};
use crate::{CookContext, CookResult, NodeDefinition, node};
use craft_material_document::Value;
use craft_texture::Image;

pub(super) fn definition() -> NodeDefinition {
    node("blur", "Blur", ATOMIC)
        .desc("Box blur with fractional pixel coverage.")
        .atomic()
        .any_in("input", "Input")
        .float("intensity", "Intensity", 10.0, 0.0, 32.0)
        .slider_range(0.0, 20.0)
        .any_out()
        .cook(blur)
}

fn blur(context: &CookContext) -> CookResult {
    blur_with(context, &mut |_, _, _| Ok(None))
}

/// Evaluate a blur. `dispatch` can supply the image from a device, and the CPU draws it when it returns `None`.
pub fn blur_with(context: &CookContext, dispatch: &mut super::BlurDispatch<'_>) -> CookResult {
    let intensity = context.f("intensity");
    let (input, source_format) = input_resize::blur_input(context, intensity);
    let passes = resolved_passes(context);
    let [reach_x, reach_y] = passes.map(|axis| axis.reach);
    let tile = passes.map(|axis| axis.tile);
    if let Some(image) = dispatch(&input, &passes, context.format)? {
        return Ok(vec![image]);
    }

    let filter = |image: Image, reach, horizontal, source| {
        if reach <= 0.0 {
            image
        } else if reach <= 2.0 {
            let step = if horizontal { [1.0, 0.0] } else { [0.0, -1.0] };
            box_filter::short_line(&image, reach, step, tile, source)
        } else {
            box_filter::axis(&image, reach, horizontal, if horizontal { tile[0] } else { tile[1] }, source, context.format)
        }
    };
    let horizontal = filter(input, reach_x, true, source_format);
    if reach_y == 0.0 {
        return Ok(vec![horizontal]);
    }
    let stored = crate::output_precision::apply(horizontal, context.format);
    Ok(vec![filter(stored, reach_y, false, context.format)])
}

pub(super) fn resolved_passes(context: &CookContext<'_>) -> [super::BlurAxis; 2] {
    const BASE_RESOLUTION: f32 = 256.0;
    let intensity = context.f("intensity");
    let radius = intensity.max(0.0) * context.w.min(context.h) as f32 / BASE_RESOLUTION;
    let pixel_size = match context.vars.get("$pixelsize") {
        Some(Value::Float2(size)) => *size,
        _ => [1.0; 2],
    };
    let [reach_x, reach_y] = pixel_size.map(|scale| {
        let reach = radius * scale - 0.5;
        if reach.is_finite() { reach.max(0.0) } else { 0.0 }
    });
    let tile = context.tiling_axes();
    [super::BlurAxis { reach: reach_x, horizontal: true, tile: tile[0] }, super::BlurAxis { reach: reach_y, horizontal: false, tile: tile[1] }]
}
