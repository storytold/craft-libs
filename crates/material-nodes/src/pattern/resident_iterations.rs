use craft_material_document::{OutputFormat, PatternGraph, Value};
use craft_texture::Kind;

use super::{ResidentQuadrants, gpu_traversal::repeated_leaf, raster, tile_runs::UNIT_WINDOW};
use crate::{
    CookContext,
    atomic::{MaterialImage, MaterialInput},
    function::flush_subnormal,
};

/// A repeated depth-zero leaf has one draw rank, even when a switch skips some visits.
/// Dynamic slot, blend and filtering choices are validated by the device before publication.
pub(super) fn parameters<'a>(
    context: &'a CookContext<'_>,
    graph: &PatternGraph,
    inputs: &[Option<&'a MaterialImage>],
    slots: &[i32],
    base_level_only: &[bool],
) -> Option<ResidentQuadrants<'a>> {
    let source = |index: usize| context.input(index).map(MaterialInput::Host).or_else(|| inputs.get(index)?.map(MaterialInput::Device));
    let background_image = source(0);
    if context.b("color_mode")
        || context.b("cull_outside")
        || background_image.is_some_and(|image| image.kind() != Kind::Gray || image.size() != [context.w, context.h])
        || context.v4("render_region") != UNIT_WINDOW
        || context.v4("tiling_region") != UNIT_WINDOW
    {
        return None;
    }

    let (leaf, switched_iterations) = repeated_leaf(graph)?;
    if switched_iterations && !slots.is_empty() {
        return None;
    }

    let (bitmap, pattern, blend, variation, extra) = if let &[slot] = slots {
        let index = slot as usize + 1;
        let input = source(index)?;
        if input.kind() != Kind::Gray {
            return None;
        }
        let format = context.input_formats.get(index).copied().unwrap_or(match input {
            MaterialInput::Device(image) => image.format,
            MaterialInput::Host(image) if image.integer_sampling() => OutputFormat::U16,
            _ => OutputFormat::F32,
        });
        if leaf.parameters.get("patterntype").and_then(Value::as_i32).is_some_and(|p| p != 1 && p != 255 + index as i32) {
            return None;
        }
        let base = base_level_only.get(index).copied().unwrap_or(false)
            || matches!(leaf.parameters.get("imagefiltering").and_then(Value::as_i32), Some(1 | 2));
        (Some((input, format, base)), 256 + slot as u32, 0, 0.0, 0.0)
    } else if slots.is_empty() {
        let pattern @ 2..=16 = leaf.parameters.get("patterntype")?.as_i32()? else { return None };
        let blend @ 0..=2 = leaf.parameters.get("blendingmode").map_or(Some(0), Value::as_i32)? else { return None };
        let variation = if pattern == 11 { 0.0 } else { leaf.parameters.get("patternsuppl").map_or(Some(0.0), Value::as_f32)? };
        let extra = if pattern == 11 { super::shape::wave_cycles(variation) } else { super::shape::inverse_width(pattern, variation) };
        if !variation.is_finite() || !extra.is_finite() || (pattern == 12 && extra == 0.0) {
            return None;
        }
        (None, pattern as u32, blend as u32, variation, extra)
    } else {
        return None;
    };
    let [red, green, blue, _] = context.v4("background");
    let background = flush_subnormal((red + green + blue) / 3.0);
    let opacity =
        flush_subnormal(raster::depth_opacities(raster::roughness(context), 0, context.value("opacity")?.as_f32()?).ok()?.first().copied()?);
    if !background.is_finite() || !opacity.is_finite() {
        return None;
    }
    let (sample_limit, copy_limit) = raster::limits(context.w, context.h);
    let mut axes = [[0.0; 4]; 11];
    let (mut level, frame) = super::resident_quadrants::frame(leaf.parameters.get("patternrotation"))?;
    level[2] = opacity;
    axes[0] = frame;
    Some(ResidentQuadrants {
        switched_iterations,
        bitmap,
        size: [context.w, context.h],
        background,
        background_image,
        tiling: context.tiling_axes(),
        window: UNIT_WINDOW,
        blend,
        pattern,
        variation,
        extra,
        copy_order: super::CopyOrder::Traversal,
        shallow_order: [0; 4],
        sample_limit,
        copy_limit,
        levels: vec![level],
        axes,
    })
}
