//! Which materials draw in the transparent pass.

use craft_raster3d::{Limits, Material, RenderError, Scene, TexInfo, sample, try_render, try_render_cpu};

use crate::quad_scene;

const WHITE: [f32; 4] = [1.0; 4];

#[test]
fn a_material_with_an_opacity_below_one_is_transparent() {
    let m = |opacity: f32| Material { opacity, ..Material::default() }.transparent();
    assert!(!m(1.0));
    assert!(m(0.9995));
    assert!(m(f32::from_bits(1.0f32.to_bits() - 1)));
    assert!(m(0.5));
}

#[test]
fn an_opaque_range_triangle_with_an_opacity_just_below_one_is_rejected() {
    let mut s = quad_scene(4, 4, &[([0.0, 0.0, 4.0, 4.0], 50.0, WHITE)]);
    s.materials[0].opacity = 0.9995;
    assert!(matches!(try_render(&s, &Limits::default()), Err(RenderError::BadMaterial(0))));
}

/// A covered quad with the same texture coordinate at each vertex, so we can test the
/// final shaded sample without a dependence on perspective, UV interpolation or geometry.
fn textured_quad(mode: u32, cutoff: f32, u: f32, wrap: u32, texels: [[f32; 4]; 2]) -> Scene {
    let mut s = quad_scene(4, 4, &[([0.0, 0.0, 4.0, 4.0], 50.0, WHITE)]);
    let m = &mut s.materials[0];
    m.alpha_mode = mode;
    m.alpha_cutoff = cutoff;
    m.tex_base = 0;
    if m.transparent() {
        s.opaque_count = 0;
    }
    for vertex in &mut s.vertices {
        vertex.uv = [u, 0.5];
    }
    s.texels = texels.to_vec();
    s.textures.push(TexInfo { offset: 0, width: 2, height: 1, wrap_u: wrap, wrap_v: 1 });
    s
}

fn center_color(s: &Scene) -> [f32; 4] {
    let (image, _) = try_render_cpu(s, &Limits::default()).unwrap();
    image.data[5]
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn alpha_consuming_base_color_preserves_visible_rgb_through_filtering() {
    // The first texel contributes no color at alpha zero, even when its hidden RGB is red.
    let texels = [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 1.0]];
    let blend = textured_quad(2, 0.5, 0.5, 1, texels);
    assert_eq!(center_color(&blend), [0.0, 0.0, 0.5, 0.5]);
    let mask = textured_quad(1, 0.25, 0.5, 1, texels);
    assert_eq!(center_color(&mask), [0.0, 0.0, 1.0, 1.0]);
    let discarded = textured_quad(1, 0.75, 0.5, 1, texels);
    assert_eq!(center_color(&discarded), [0.0; 4]);

    // A partially transparent texel still contributes its proportional color.
    let mixed = textured_quad(2, 0.5, 0.5, 1, [[1.0, 0.0, 0.0, 0.25], [0.0, 0.0, 1.0, 0.75]]);
    assert_eq!(center_color(&mixed), [0.125, 0.0, 0.375, 0.5]);
    let extreme = textured_quad(2, 0.5, 0.5, 1, [[f32::MAX, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 1.0]]);
    assert_eq!(center_color(&extreme), [0.0, 0.0, 0.5, 0.5]);
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn alpha_weighted_base_color_respects_the_existing_texture_wrap() {
    let texels = [[0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 1.0]];
    assert_eq!(center_color(&textured_quad(2, 0.5, 0.0, 0, texels)), [0.0, 0.0, 0.5, 0.5]);
    assert_eq!(center_color(&textured_quad(2, 0.5, 0.0, 1, texels)), [0.0; 4]);
    assert_eq!(center_color(&textured_quad(2, 0.5, 0.0, 2, texels)), [0.0; 4]);
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn opaque_and_data_color_samples_keep_straight_channel_filtering() {
    let texels = [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 1.0]];
    let opaque = textured_quad(0, 0.5, 0.5, 1, texels);
    assert_eq!(center_color(&opaque), [0.5, 0.0, 0.5, 1.0]);
    assert_eq!(sample(&opaque.textures[0], &opaque.texels, 0.5, 0.5), [0.5, 0.0, 0.5, 0.5]);
    let no_cutoff = textured_quad(1, 0.0, 0.5, 1, texels);
    assert_eq!(center_color(&no_cutoff), [0.5, 0.0, 0.5, 1.0]);
    let mut emissive = textured_quad(0, 0.5, 0.5, 1, texels);
    let m = &mut emissive.materials[0];
    m.base = [0.0, 0.0, 0.0, 1.0];
    m.tex_base = -1;
    m.tex_emissive = 0;
    m.emissive = [1.0; 3];
    assert_eq!(center_color(&emissive), [0.5, 0.0, 0.5, 1.0]);
}
