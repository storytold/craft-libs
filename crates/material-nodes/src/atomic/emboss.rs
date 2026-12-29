use super::ATOMIC;
use crate::{CookContext, CookResult, NodeDefinition, node};
use craft_material_document::Value;
use craft_texture::{Image, Kind};

pub(super) fn definition() -> NodeDefinition {
    node("emboss", "Emboss", ATOMIC)
        .desc("Lights the input with the relief of a height map.")
        .atomic()
        .any_in("input", "Input")
        .gray_in("height", "Intensity input")
        .float("intensity", "Intensity", 5.0, 0.0, 32.0)
        .slider_range(0.0, 10.0)
        .angle("light_angle", "Light angle", 0.0)
        .color("highlight", "Highlight color", [1.0, 1.0, 1.0, 1.0])
        .color("shadow", "Shadow color", [0.0; 4])
        .any_out()
        .cook(emboss)
}

pub(super) fn lighting(context: &CookContext, kind: Kind) -> ([f32; 2], [f32; 3], [f32; 3]) {
    let pixel_size = match context.vars.get("$pixelsize") {
        Some(Value::Float2(size)) => *size,
        _ => [1.0; 2],
    };
    let (sin, cos) = (context.f("light_angle") * std::f32::consts::TAU).sin_cos();
    let intensity = context.f("intensity") * (context.w.min(context.h) as f32 / 256.0);
    let light_x = cos * pixel_size[0] * intensity;
    let light_y = sin * pixel_size[1] * intensity;
    let tint = |id: &str| {
        let color @ [r, g, b, _] = context.v4(id);
        if kind == Kind::Gray { [crate::ops::mean_rgb(color); 3] } else { [r, g, b] }
    };
    let highlight = tint("highlight");
    let shadow = tint("shadow").map(|v| 1.0 - v);
    ([light_x, light_y], highlight, shadow)
}

fn emboss(context: &CookContext) -> CookResult {
    let input = context.any_or(0, Kind::Gray, [0.0; 4]);
    let height_map = context.gray_or(1, 0.0);
    let ([light_x, light_y], highlight, shadow) = lighting(context, input.kind());
    let tiling = context.tiling_axes();

    Ok(vec![Image::generate(context.w, context.h, input.kind(), |x, y| {
        let (x, y) = (i64::from(x), i64::from(y));
        let center = height_map.get_gray(x, y, false);
        let dx = center - height_map.get_axes(x - 1, y, tiling)[0];
        let dy = center - height_map.get_axes(x, y - 1, tiling)[0];
        let light = light_y.mul_add(dy, light_x * dx);
        let mut pixel = input.get(x, y, false);
        let weights = if light >= 0.0 { highlight } else { shadow };
        for (value, weight) in pixel.iter_mut().zip(weights) {
            *value = light.mul_add(weight, *value);
        }
        pixel
    })])
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_material_document::OutputFormat;
    use std::collections::BTreeMap;

    #[test]
    fn a_gray_tint_with_an_overflowing_channel_sum_stays_finite() {
        let inputs = [None, Some(Image::gray(2, 2, |x, _| x as f32))];
        let params = BTreeMap::from([("intensity".into(), Value::Float(32.0)), ("highlight".into(), Value::Color([f32::MAX; 4]))]);
        let context = CookContext {
            w: 2,
            h: 2,
            seed: 0,
            format: OutputFormat::F32,
            tile: false,
            inputs: &inputs,
            input_formats: &[OutputFormat::F32; 2],
            params: &params,
            resource: &|_| None,
            vars: &BTreeMap::new(),
        };
        let output = emboss(&context).unwrap();
        let lit = output[0].get_gray(1, 0, false);
        assert!(lit.is_finite() && lit > 0.0);
    }
}
