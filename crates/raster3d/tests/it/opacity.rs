//! Which materials draw in the transparent pass.

use craft_raster3d::{Limits, Material, RenderError, try_render};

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
