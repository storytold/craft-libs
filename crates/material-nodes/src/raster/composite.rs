use craft_texture::{Image, Kind};

use crate::{CookContext, ops::mean_rgb};

fn background(context: &CookContext) -> Image {
    let kind = if context.b("color_mode") { Kind::Color } else { Kind::Gray };
    match context.input(0) {
        Some(image) if image.kind() == kind => image.resize(context.w, context.h, context.tile),

        // An incompatible connection replaces the constant background with empty pixels
        Some(_) => Image::filled(1, 1, kind, [0.0; 4]),
        None => {
            let color = context.v4("background");
            Image::filled(1, 1, kind, if kind == Kind::Gray { [mean_rgb(color); 4] } else { color })
        }
    }
}

pub(crate) fn text_background(context: &CookContext) -> Image {
    let background = background(context);
    if (background.width(), background.height()) == craft_texture::clamp_size(context.w, context.h) {
        background
    } else {
        Image::filled(context.w, context.h, background.kind(), background.get(0, 0, false))
    }
}

pub(crate) fn composite_text(context: &CookContext, coverage: impl Fn(u32, u32) -> f32 + Sync) -> Image {
    let background = background(context);
    let font = context.value("font_color").and_then(craft_material_document::Value::as_vec4).unwrap_or([1.0; 4]);
    let font = if background.kind() == Kind::Gray { [mean_rgb(font); 4] } else { font };
    Image::generate(context.w, context.h, background.kind(), |x, y| {
        let ink = coverage(x, y).clamp(0.0, 1.0);
        let pixel = background.get(i64::from(x), i64::from(y), false);
        std::array::from_fn(|channel| (1.0 - ink).mul_add(pixel[channel], ink * font[channel]))
    })
}

pub(crate) fn composite(context: &CookContext, foreground: impl Fn(u32, u32) -> [f32; 4] + Sync) -> Image {
    let background = background(context);
    let kind = background.kind();

    // Clamped sampling broadcasts constant backgrounds from one pixel
    Image::generate(context.w, context.h, kind, |x, y| {
        let foreground = foreground(x, y);
        let background = background.get(i64::from(x), i64::from(y), false);
        let foreground_alpha = foreground[3].clamp(0.0, 1.0);
        if foreground_alpha == 0.0 {
            // Empty content must preserve hidden RGB in a transparent background
            return background;
        }

        let background_alpha = background[3].clamp(0.0, 1.0) * (1.0 - foreground_alpha);
        let alpha = foreground_alpha + background_alpha;
        if alpha <= 0.0 {
            return [0.0; 4];
        }

        let channel = |index: usize| (foreground[index] * foreground_alpha + background[index] * background_alpha) / alpha;
        let pixel = [channel(0), channel(1), channel(2), alpha];
        if kind == Kind::Gray { [mean_rgb(pixel), 0.0, 0.0, 0.0] } else { pixel }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_material_document::OutputFormat;
    use craft_texture::MAX_SIDE;
    use std::collections::BTreeMap;

    #[test]
    fn text_keeps_the_connected_background_at_the_clamped_width() {
        let inputs = [Some(Image::gray(MAX_SIDE, 1, |x, _| x as f32))];
        let context = CookContext {
            w: MAX_SIDE + 1,
            h: 1,
            seed: 0,
            format: OutputFormat::F32,
            input_formats: &[],
            tile: false,
            inputs: &inputs,
            params: &BTreeMap::new(),
            resource: &|_| None,
            vars: &BTreeMap::new(),
        };
        let image = text_background(&context);
        assert_eq!(image.width(), MAX_SIDE);
        assert!(image.get(i64::from(MAX_SIDE - 1), 0, false)[0] > image.get(0, 0, false)[0]);
    }
}
