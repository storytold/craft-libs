use super::ATOMIC;
use crate::{CookContext, CookResult, NodeDefinition, node};
use craft_texture::{Image, Kind};

pub(super) fn definition() -> NodeDefinition {
    node("normal", "Normal", ATOMIC)
        .desc("Uses neighboring height samples to calculate the surface normal in tangent space.")
        .atomic()
        .gray_in("input", "Input")
        .float("intensity", "Intensity", 1.0, 0.0, 10.0)
        .slider_range(0.0, 3.0)
        .boolean("opengl", "Normal format", false)
        .modes(["OpenGL", "DirectX"])
        .boolean("height_alpha", "Alpha channel", true)
        .modes(["Use input height", "Opaque"])
        .color_out()
        .cook(normal)
}

fn normal(context: &CookContext) -> CookResult {
    let height_map = context.gray_or(0, 0.0);
    let intensity = resolved_intensity(context);

    Ok(vec![height_to_normal(&height_map, intensity, !context.b("opengl"), context.tile, context.b("height_alpha"))])
}

pub(super) fn resolved_intensity(context: &CookContext<'_>) -> f32 {
    const BASE_RESOLUTION: f32 = 256.0;
    context.f("intensity") * context.w as f32 / BASE_RESOLUTION
}

/// A normal map from the slope of a height map. `directx` flips the green channel, and `alpha_height` stores the
/// height in alpha.
pub fn height_to_normal(height_map: &Image, intensity: f32, directx: bool, tile: bool, alpha_height: bool) -> Image {
    Image::generate(height_map.width(), height_map.height(), Kind::Color, |x, y| {
        // Backward differences place a wrapped discontinuity on its owning pixel
        let height = height_map.get_gray(x as i64, y as i64, tile);
        let dx = height - height_map.get_gray(x as i64 - 1, y as i64, tile);
        let dy = height - height_map.get_gray(x as i64, y as i64 - 1, tile);
        let (nx, ny, nz) = (-dx * intensity, dy * intensity, 1.0);
        let length = (nx * nx + ny * ny + nz * nz).sqrt();
        let [nx, ny, nz] =
            if length.is_finite() { [nx / length, ny / length, nz / length] } else { steep_normal(height_map, [x, y], intensity, tile) };
        let ny = if directx { -ny } else { ny };
        let alpha = if alpha_height { height } else { 1.0 };
        [nx * 0.5 + 0.5, ny * 0.5 + 0.5, nz * 0.5 + 0.5, alpha]
    })
}

/// The unit normal of a slope whose squared length has no finite `f32`.
fn steep_normal(height_map: &Image, [x, y]: [u32; 2], intensity: f32, tile: bool) -> [f32; 3] {
    let height = |x: i64, y: i64| f64::from(height_map.get_gray(x, y, tile));
    let (x, y) = (i64::from(x), i64::from(y));
    let nx = (height(x - 1, y) - height(x, y)) * f64::from(intensity);
    let ny = (height(x, y) - height(x, y - 1)) * f64::from(intensity);
    let length = (nx * nx + ny * ny + 1.0).sqrt();
    [nx, ny, 1.0].map(|component| (component / length) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_steep_finite_step_keeps_a_unit_normal() {
        for step in [1e10, 1e20, f32::MAX] {
            let map = Image::gray(4, 4, |x, _| if x < 2 { -step } else { step });
            let normal = height_to_normal(&map, 1.0, false, false, false).get(2, 1, false);
            assert_eq!(normal, [0.0, 0.5, 0.5, 1.0], "{step}");
        }

        let diagonal = Image::gray(4, 4, |x, y| (x + y) as f32 * 1e30);
        let [r, g, b, _] = height_to_normal(&diagonal, 1.0, false, false, false).get(2, 2, false);
        let length = [r, g, b].map(|channel| (channel * 2.0 - 1.0).powi(2)).iter().sum::<f32>();
        assert!((length - 1.0).abs() < 1e-5 && r < 0.2 && g > 0.8, "{r} {g} {b}");
    }
}
