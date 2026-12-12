//! Triangles that cross the near plane (ndc depth 1), where clipping rounds.

use craft_raster3d::{Limits, Material, Scene, Vertex, try_render};

use crate::quad_scene;

const WHITE: [f32; 4] = [1.0; 4];

/// A `w` × `h` scene with an identity clip transform and an unlit, double-sided white material
/// whose triangles are those of `corners` (clip positions, three per triangle), all opaque.
fn identity_scene(w: u32, h: u32, corners: &[[f32; 3]]) -> Scene {
    let mut s = quad_scene(w, h, &[]);
    s.materials.push(Material { unlit: true, double_sided: true, ..Material::default() });
    s.clip = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    for &pos in corners {
        s.vertices.push(Vertex { pos, normal: [0.0, 0.0, -1.0], uv: [0.0; 2], tangent: [1.0, 0.0, 0.0, 1.0], material: 0 });
    }
    s.indices = (0..corners.len() as u32).collect();
    s.opaque_count = corners.len() as u32;
    s
}

#[test]
fn a_near_plane_crossing_that_rounds_far_off_the_plane_is_still_drawn() {
    // The f32 crossings of the edges to the middle corner land more than 4 ulps past depth 1.
    let s = identity_scene(5, 5, &[[-1.0, -0.5, 0.264_506_85], [0.0, 8.690_391, 13.783_444], [1.0, -0.5, 0.264_506_85]]);
    let t = try_render(&s, &Limits::default()).unwrap();
    // Clipped at depth 1 the triangle spans ndc y -0.5 to 0, whose top edge runs through the
    // centers of row 2, so rows 2 and 3 are covered.
    for (i, c) in t.color.iter().enumerate().take(20).skip(10) {
        assert_eq!(*c, WHITE, "pixel {i}");
    }
}

#[test]
fn triangles_that_share_an_edge_crossing_the_near_plane_leave_no_gap() {
    // Only the first triangle has a second crossing that lands far off the plane; the shared
    // edge's crossing is the same in both, so the pixel center beside it stays covered.
    let (a, b) = ([-0.3, -0.51, 0.0], [12.0, 20.4, 13.783_444]);
    let s = identity_scene(5, 5, &[a, b, [1.0, -0.5, 0.264_506_85], b, a, [-0.5, 1.0, 1.0]]);
    let t = try_render(&s, &Limits::default()).unwrap();
    assert_eq!(t.color[12][3], 1.0, "{:?}", t.color);
}

#[test]
fn triangles_that_share_an_edge_crossing_both_depth_planes_leave_no_gap() {
    let (a, b) = ([-1.0, -0.03, -8.44], [1.0, 0.03, 9.44]);
    let s = identity_scene(1, 1, &[a, b, [0.0, 1.0, 0.5], b, a, [0.0, -1.0, 0.5]]);
    let t = try_render(&s, &Limits::default()).unwrap();
    assert_eq!(t.color[0][3], 1.0);
}

#[test]
fn a_clipped_near_plane_edge_with_rounded_depth_below_one_is_drawn() {
    // Both generated corners have z = 1 - 2^-24 and lie along screen row 2.
    let s = identity_scene(5, 5, &[[-1.0, -0.5, 0.0], [0.0, 2623.5002, 5248.0], [1.0, -0.5, 0.0]]);
    let t = try_render(&s, &Limits::default()).unwrap();
    for x in 0..5 {
        assert_eq!(t.color[2 * 5 + x], WHITE, "column {x}");
    }
}

#[test]
fn a_depth_crossing_that_overflows_f32_is_still_clipped_in_f64() {
    // The edges to the third corner cross the far plane with a depth difference that overflows
    // f32, so the polygon is clipped again in f64, which keeps the left pixel center inside.
    let mut s = identity_scene(2, 1, &[[-6.099998e37, 8e37, 5e37], [-6.099998e37, -8e37, 5e37], [2.4799903e37, 0.0, -3.4e38]]);
    s.clip[3][3] = 1e38;
    let t = try_render(&s, &Limits::default()).unwrap();
    assert_eq!(t.color[0][3], 1.0);
}

#[test]
fn a_subnormal_depth_crossing_with_positive_w_is_still_drawn() {
    let mut s = identity_scene(1, 1, &[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    let scale = f32::from_bits(1);
    s.clip = [[-12.0, 10.0, 0.0, 0.0], [-8.0, -9.0, 10.0, 0.0], [8.0, -7.0, 1.0, 0.0], [-7.0, 8.0, 0.0, 0.0]];
    for row in &mut s.clip {
        for v in row {
            *v *= scale;
        }
    }
    let t = try_render(&s, &Limits::default()).unwrap();
    assert_eq!(t.color[0], WHITE);
}

#[test]
fn a_subnormal_depth_crossing_preserves_projected_edge_coverage() {
    let mut s = identity_scene(5, 5, &[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    let scale = f32::from_bits(1);
    s.clip = [[3.0, -2.0, -2.0, 0.0], [0.0, -6.0, 5.0, 0.0], [8.0, 5.0, 3.0, 0.0], [5.0, 8.0, 4.0, 0.0]];
    for row in &mut s.clip {
        for v in row {
            *v *= scale;
        }
    }
    let t = try_render(&s, &Limits::default()).unwrap();
    assert_eq!(t.color[3 * 5 + 2], WHITE);
}
