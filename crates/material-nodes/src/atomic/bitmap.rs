use super::bitmap_placement::BitmapPlacement;
use super::{ATOMIC, BlurExecution, BlurExecutor, MaterialImage, MaterialInput, MaterialPass, MaterialPlane};
use crate::{CookContext, CookResult, NodeDefinition, node};
use craft_material_document::OutputFormat;
use craft_texture::{Image, Kind};
use std::sync::{Arc, atomic::AtomicBool};

pub(super) fn definition() -> NodeDefinition {
    node("bitmap", "Bitmap", ATOMIC)
        .desc("A bitmap resource of the package, resampled to the node size.")
        .atomic()
        .generator()
        .resource("resource", "Bitmap resource")
        .choice("colour_space", "Color space", &["sRGB", "Linear", "From file"], 2)
        .boolean("color_mode", "Color output", true)
        .choice("resize_mode", "Resize mode", &["Stretch", "Keep aspect ratio", "No resize"], 0)
        .choice("resize_method", "Resize method", &["Smooth", "Nearest"], 0)
        .choice("alignment", "Alignment", &["Centered", "Top left"], 0)
        .color("padding", "Padding color", [0.0, 0.0, 0.0, 0.0])
        .any_out()
        .cook(bitmap)
}

fn bitmap(context: &CookContext) -> CookResult {
    let name = context.text("resource");
    let source = context.bitmap_resource(name);
    if let Some(placement) = BitmapPlacement::of(context)
        && let Some(source) = source.as_ref()
    {
        return Ok(vec![placement.image(source, [context.w, context.h], context.b("color_mode"), OutputFormat::F32, context.format, None)?]);
    }

    let image = bitmap_image(source, name, [context.w, context.h], context.b("color_mode"), context.tile, context.format)?;

    Ok(vec![image])
}

/// Whether a grayscale node of this size takes the channel mean of an integer image. Other bitmaps give their luminance.
pub(super) fn reads_stored_levels(image: &Image, [w, h]: [u32; 2]) -> bool {
    image.integer_sampling() && [image.width(), image.height(), w, h].into_iter().all(u32::is_power_of_two)
}

/// Cook an already decoded resource, including recovery after a failed device submission.
pub fn bitmap_image(source: Option<Image>, name: &str, [w, h]: [u32; 2], color: bool, tile: bool, format: OutputFormat) -> Result<Image, String> {
    let image = match source {
        Some(image)
            if reads_stored_levels(&image, [w, h]) && ((image.width(), image.height()) != (w, h) || (!color && image.kind() == Kind::Color)) =>
        {
            // The first filtered level converts RGB to its channel mean before storing it.
            let kind = if color { image.kind() } else { Kind::Gray };
            crate::resize_bound_image(image, (w, h), kind, OutputFormat::U16, format, [false; 2])
        }
        Some(image) => image.resize(w, h, tile),
        None if name.is_empty() => Image::generate_uv(w, h, Kind::Color, |u, v| {
            let c = if ((u * 8.0) as i32 + (v * 8.0) as i32) % 2 == 0 { 0.8 } else { 0.2 };
            [c, c, c, 1.0]
        }),
        None => return Err(format!("no bitmap resource `{name}`")),
    };

    Ok(if color { image.to_color() } else { image.to_gray() })
}

pub(super) fn gpu_bitmap(
    context: &CookContext<'_>,
    source: Option<MaterialInput<'_>>,
    executor: &dyn BlurExecutor,
    cancel: Option<&AtomicBool>,
) -> Option<(Kind, Arc<dyn MaterialPlane>, BlurExecution)> {
    let target = [context.w, context.h];
    let kind = if context.b("color_mode") { Kind::Color } else { Kind::Gray };
    let Some(source) = source else {
        if !context.text("resource").is_empty() {
            return None;
        }

        let (plane, execution) = executor.material_pass(&MaterialPass::Bitmap, &[], target, kind, context.format, cancel)?;
        return Some((kind, plane, execution));
    };

    // Placed, padded or nearest-sampled bitmaps draw on the host
    if BitmapPlacement::of(context).is_some() {
        return None;
    }

    let MaterialInput::Host(image) = source else { return None };
    if !image.is_portable_unorm() {
        return None;
    }

    if !image.integer_sampling() {
        if super::material_pass::oversized_box(source.size(), target) {
            return None;
        }

        // The upload tag leaves the decoded samples and CPU fallback unchanged
        // LinearBitmap reads raw floats with Image::resize weights
        let upload = image.clone().with_integer_sampling(true);
        let pass = MaterialPass::LinearBitmap { tile: context.tile };
        let (plane, execution) = executor.material_pass(&pass, &[Some(MaterialInput::Host(&upload))], target, kind, context.format, cancel)?;
        return Some((kind, plane, execution));
    }

    // Odd raster filtering and its distinct sampled precision stay with the external image bridge
    if (source.size() != target || source.kind() == Kind::Color && kind == Kind::Gray)
        && !source.size().into_iter().chain(target).all(u32::is_power_of_two)
    {
        return None;
    }

    let mut previous = None;
    let mut stats = None;
    loop {
        let input = previous.as_ref().map(MaterialInput::Device).unwrap_or(source);
        let [w, h] = input.size();
        let (x, y) = crate::texture_sampler::next_bound_size((w, h), (target[0], target[1]));
        let last = [x, y] == target;

        // Reduce RGB before the first store, but defer expansion of a gray source to its final level
        let stored = if last || kind == Kind::Gray { kind } else { input.kind() };
        let (plane, execution) = executor.material_pass(&MaterialPass::Bitmap, &[Some(input)], [x, y], stored, context.format, cancel)?;
        super::accumulate_execution(&mut stats, execution);
        if last {
            return Some((kind, plane, stats?));
        }

        previous = Some(MaterialImage::new([x, y], stored, context.format, plane, || None));
    }
}
