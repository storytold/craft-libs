use super::ATOMIC;
use crate::{CookContext, CookResult, NodeDefinition, node};
use craft_material_document::Value;
use craft_texture::{Image, Kind};

mod mask_field;

pub(super) fn definition() -> NodeDefinition {
    node("distance", "Distance", ATOMIC)
        .desc("Grows white areas of a mask into a distance gradient; with a source, spreads its colors outward.")
        .atomic()
        .gray_in("mask", "Mask input")
        .any_in("source", "Source input")
        .boolean("color_mode", "Color output", false)
        .float("distance", "Maximum distance", 10.0, 0.0, 256.0)
        .choice("metric", "Distance metric", &["Euclidean", "Manhattan", "Chebyshev"], 0)
        .boolean("combine", "Distance output", true)
        .modes(["Combine with source", "Source only"])
        .any_out()
        .cook(distance)
}

fn distance(context: &CookContext) -> CookResult {
    let mask = context.gray_or(0, 0.0);
    let source = context.sized(1);
    let kind = if context.b("color_mode") { Kind::Color } else { Kind::Gray };
    // An incompatible source produces zero channels. Only a disconnected source produces a mask ramp.
    if source.as_ref().is_some_and(|image| image.kind() != kind) {
        return Ok(vec![Image::filled(mask.width(), mask.height(), kind, [0.0; 4])]);
    }
    let (radius, stretched) = controls(context, [mask.width(), mask.height()]);
    let image = mask_field::render(&mask, source.as_ref(), radius, context.tiling_axes(), context.i("metric"), context.b("combine"), stretched)?;
    Ok(vec![if kind == Kind::Color && image.is_gray() { image.to_color() } else { image }])
}

fn controls(context: &CookContext<'_>, [width, height]: [u32; 2]) -> (f32, bool) {
    let radius = (context.f("distance").max(0.0) * (width.min(height) as f32 / 256.0)).min(f32::MAX);
    let stretched = context.vars.get("$pixelratio").and_then(Value::as_i32) == Some(0);
    (radius, stretched)
}

pub(super) fn gpu_pass(context: &CookContext<'_>, mask: Option<Kind>, source: Option<Kind>) -> Option<(super::MaterialPass, Kind)> {
    let size = [context.w, context.h];
    let kind = if context.b("color_mode") { Kind::Color } else { Kind::Gray };
    if source.is_some_and(|source| source != kind) {
        return Some((super::MaterialPass::Uniform { color: [0.0; 4] }, kind));
    }

    // Compute a center word exactly with a 32-bit numerator and a power-of-two denominator
    if mask == Some(Kind::Color) || !size.into_iter().all(|side| side.is_power_of_two() && side <= u32::from(u16::MAX)) {
        return None;
    }

    let (radius, stretched) = controls(context, size);
    let tile = context.tiling_axes();
    let units = mask_field::units(size, stretched);
    let jumps = if radius / units[0].min(units[1]) < 0.5 {
        Vec::new()
    } else {
        mask_field::steps(size, radius, tile)
            .map(|[dx, dy]| {
                let [left, _, right] = mask_field::offsets(dx);
                let [above, _, below] = mask_field::offsets(dy);
                [left, right, above, below]
            })
            .collect()
    };
    Some((super::MaterialPass::Distance { radius, tile, units, jumps, metric: context.i("metric"), combine: context.b("combine") }, kind))
}
