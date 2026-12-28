use super::ATOMIC;
use super::input_resize::sampled_input;
use crate::{CookContext, CookResult, NodeDefinition, node};
use craft_texture::Image;

pub(super) fn definition() -> NodeDefinition {
    node("sharpen", "Sharpen", ATOMIC)
        .desc("Sharpens local contrast with a four-neighbor Laplacian.")
        .atomic()
        .any_in("input", "Input")
        .float("intensity", "Intensity", 1.0, 0.0, 10.0)
        .slider_range(0.0, 3.0)
        .boolean("keep_alpha", "Alpha channel", false)
        .modes(["Preserve alpha", "Sharpen alpha"])
        .any_out()
        .cook(sharpen)
}

fn sharpen(context: &CookContext) -> CookResult {
    let (input, format) = sampled_input(context, 0);
    let (width, height) = craft_texture::clamp_size(context.w, context.h);
    let same_size = (width, height) == (input.width(), input.height());
    let [horizontal, vertical, center_weight] = weights(context);
    let tile = context.tiling_axes();
    let keep_alpha = context.b("keep_alpha");

    Ok(vec![Image::generate(context.w, context.h, input.kind(), |x, y| {
        let offsets = [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1)];
        let [center, left, right, top, bottom] = if same_size {
            offsets.map(|(dx, dy)| input.get_axes(i64::from(x) + dx, i64::from(y) + dy, tile))
        } else {
            let u = (x as f32 + 0.5) / width as f32;
            let v = (y as f32 + 0.5) / height as f32;
            offsets.map(|(dx, dy)| {
                let uv = [u + dx as f32 / input.width() as f32, v + dy as f32 / input.height() as f32];
                crate::texture_sampler::sample(&input, uv, tile, format, None)
            })
        };
        std::array::from_fn(|channel| {
            // Kept alpha passes the input's own coverage; color is sharpened either way
            if keep_alpha && channel == 3 {
                return center[3];
            }

            let [center, left, right, top, bottom] = [center[channel], left[channel], right[channel], top[channel], bottom[channel]];
            let sum = center.mul_add(center_weight, -horizontal * left);
            let sum = right.mul_add(-horizontal, sum);
            let sum = top.mul_add(-vertical, sum);
            let result = bottom.mul_add(-vertical, sum);
            if result.is_finite() || ![center, left, right, top, bottom].iter().all(|v| v.is_finite()) {
                return result;
            }

            // A finite HDR plateau can overflow the weighted center before its neighbors cancel
            let center = f64::from(center);
            let across = 2.0 * center - (f64::from(left) + f64::from(right));
            let down = 2.0 * center - (f64::from(top) + f64::from(bottom));
            (center + across * f64::from(horizontal) + down * f64::from(vertical)) as f32
        })
    })])
}

pub(super) fn weights(context: &CookContext<'_>) -> [f32; 3] {
    let intensity = context.f("intensity");
    let short_side = context.w.min(context.h) as f32;
    let horizontal = intensity * short_side / context.w.max(1) as f32;
    let vertical = intensity * short_side / context.h.max(1) as f32;
    [horizontal, vertical, 1.0 + 2.0 * (horizontal + vertical)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve_params;
    use craft_material_document::{OutputFormat, Value};
    use craft_texture::Kind;
    use std::collections::BTreeMap;

    fn sharpened(keep_alpha: bool) -> Image {
        // An alpha step with constant color
        let input = Image::generate(8, 1, Kind::Color, |x, _| [0.5, 0.5, 0.5, if x < 4 { 0.7 } else { 0.3 }]);
        let inputs = [Some(input)];
        let params =
            resolve_params(&definition(), &BTreeMap::from([("intensity".into(), Value::Float(4.0)), ("keep_alpha".into(), Value::Bool(keep_alpha))]));
        let vars = BTreeMap::new();
        let context = CookContext {
            input_formats: &[OutputFormat::F32],
            format: OutputFormat::F32,
            w: 8,
            h: 1,
            seed: 0,
            tile: false,
            inputs: &inputs,
            params: &params,
            resource: &|_| None,
            vars: &vars,
        };
        sharpen(&context).unwrap().remove(0)
    }

    #[test]
    fn kept_alpha_passes_the_input_coverage_and_processed_alpha_sharpens_it() {
        let (kept, processed) = (sharpened(true), sharpened(false));
        let alpha = |image: &Image, x: i64| image.get(x, 0, false)[3];

        assert_eq!((alpha(&kept, 3), alpha(&kept, 4)), (0.7, 0.3), "kept alpha is the input's");
        assert!(alpha(&processed, 3) > 0.7 && alpha(&processed, 4) < 0.3, "processed alpha overshoots at the step");
    }
}
