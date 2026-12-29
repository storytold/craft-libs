//! The ray tracer: agreement with the rasterizer, shadows, transparency, limits and cancellation.

use std::sync::atomic::{AtomicU64, Ordering};

use craft_raster3d::{Light, Limits, Material, RayTraceOptions, RenderError, Scene, Target, try_ray_trace, try_render};

use crate::{limits, lit_scene, quad_scene, texture};

const WHITE: [f32; 4] = [1.0; 4];

fn options(f: impl FnOnce(&mut RayTraceOptions)) -> RayTraceOptions {
    let mut o = RayTraceOptions::default();
    f(&mut o);
    o
}

fn trace(s: &Scene, o: &RayTraceOptions) -> Target {
    try_ray_trace(s, o, &Limits::default(), &|_, _| true).unwrap()
}

fn one_sample() -> RayTraceOptions {
    options(|o| o.samples = 1)
}

fn close(a: [f32; 4], b: [f32; 4], by: f32) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= by)
}

/// A light that shines straight into the picture, of kind 0 (parallel), 1 (spot) or 2 (point).
/// A spot or point light is at the camera's plane above the middle of a 16 × 16 scene.
fn light(kind: u32) -> Light {
    Light {
        kind,
        pos: [8.0, 8.0, 0.0],
        dir: [0.0, 0.0, 1.0],
        color: [1.0; 3],
        cos_inner: 0.5,
        cos_outer: 0.4,
        falloff: 0,
        radius: 0.0,
        falloff_distance: 0.0,
        shadow: 0,
        shadow_darkness: 1.0,
        shadow_diffusion: 0.0,
    }
}

/// A 16 × 16 view of a lit white wall at depth 100, with an unseen shadow caster over its middle at
/// depth 50.
fn shadowed_wall(lights: Vec<Light>) -> Scene {
    let mut s = quad_scene(16, 16, &[([-50.0, -50.0, 66.0, 66.0], 100.0, WHITE), ([6.0, 6.0, 10.0, 10.0], 50.0, WHITE)]);
    s.materials[0].unlit = false;
    s.materials[1].visible = false;
    s.materials[1].casts_shadows = true;
    s.lights = lights;
    s
}

fn red(t: &Target, x: usize, y: usize) -> f32 {
    t.color[y * t.width as usize + x][0]
}

#[test]
fn a_scene_without_shadows_matches_the_rasterizer() {
    for ortho in [false, true] {
        let mut s = lit_scene((120, 90), 1, ortho);
        for l in &mut s.lights {
            l.shadow = -1;
        }
        s.env.as_mut().unwrap().shadow = -1;
        let raster = try_render(&s, &Limits::default()).unwrap();
        let ray = trace(&s, &one_sample());
        let differ = (0..raster.color.len())
            .filter(|&i| {
                let (a, b) = (raster.depth[i], ray.depth[i]);
                !close(raster.color[i], ray.color[i], 2e-3) || !(a == b || (a - b).abs() <= 1e-3 * a.abs())
            })
            .count();
        // Pixels whose centers are within rounding of an edge can go either way.
        assert!(differ * 200 < raster.color.len(), "ortho {ortho}: {differ} pixels differ");
    }
}

#[test]
fn every_kind_of_light_casts_a_shadow_without_shadow_maps() {
    for kind in [0, 1, 2] {
        let s = shadowed_wall(vec![Light { shadow_darkness: 0.75, ..light(kind) }]);
        let t = trace(&s, &one_sample());
        let open = trace(&shadowed_wall(vec![Light { shadow: -1, ..light(kind) }]), &one_sample());
        // The caster is over the middle and leaves the corner alone.
        assert!(red(&open, 8, 8) > 0.0);
        assert!((red(&t, 8, 8) - 0.25 * red(&open, 8, 8)).abs() < 1e-5, "kind {kind}");
        assert_eq!(red(&t, 0, 0), red(&open, 0, 0), "kind {kind}");
    }
}

#[test]
fn each_light_keeps_its_own_shadow() {
    let aside = Light { dir: [0.6, 0.0, 0.8], ..light(0) };
    let [both, straight, slanted] = [vec![light(0), aside], vec![light(0)], vec![aside]].map(|lights| trace(&shadowed_wall(lights), &one_sample()));
    for i in 0..both.color.len() {
        assert!((both.color[i][0] - straight.color[i][0] - slanted.color[i][0]).abs() < 1e-5, "pixel {i}");
    }
    assert_eq!(red(&straight, 8, 8), 0.0);
    assert!(red(&both, 8, 8) > 0.0, "the slanted light passes beside the caster");
}

#[test]
fn a_larger_light_gives_a_wider_soft_edge() {
    // Pixels that are neither in full light nor in full shadow.
    let soft = |kind: u32, o: RayTraceOptions| {
        let s = shadowed_wall(vec![light(kind)]);
        let t = trace(&s, &o);
        let open = trace(&shadowed_wall(vec![Light { shadow: -1, ..light(kind) }]), &o);
        t.color.iter().zip(&open.color).filter(|(c, o)| c[0] > 0.02 * o[0] && c[0] < 0.98 * o[0]).count()
    };
    let by_radius = [0.0, 2.0, 4.0].map(|r| soft(2, options(|o| (o.samples, o.light_radius) = (64, r))));
    assert!(by_radius[0] < by_radius[1] && by_radius[1] < by_radius[2], "{by_radius:?}");
    let by_angle = [0.0, 0.02, 0.05].map(|a| soft(0, options(|o| (o.samples, o.light_angle) = (64, a))));
    assert!(by_angle[0] < by_angle[1] && by_angle[1] < by_angle[2], "{by_angle:?}");
}

#[test]
fn the_seed_changes_the_pattern_and_nothing_else_does() {
    let s = shadowed_wall(vec![light(2)]);
    let at = |seed: u32| trace(&s, &options(|o| (o.samples, o.light_radius, o.seed) = (4, 4.0, seed)));
    assert_eq!(at(1), at(1));
    assert_ne!(at(1), at(2));
}

#[test]
fn a_nearby_caster_darkens_ambient_light() {
    // The caster hangs over the middle of the wall, 50 away from it.
    let mut s = shadowed_wall(vec![]);
    s.ambient = [1.0; 3];
    let at = |s: &Scene, distance: f32| trace(s, &options(|o| (o.samples, o.ambient_distance) = (256, distance)));
    let open = red(&at(&s, 0.0), 8, 8);
    assert!(open > 0.0);
    assert_eq!(red(&at(&s, 40.0), 8, 8), open, "the caster is out of reach");
    for v in &mut s.vertices[4..] {
        v.pos[2] = 98.0;
    }
    let near = at(&s, 40.0);
    assert!(red(&near, 8, 8) < 0.7 * open);
    assert!(red(&near, 8, 8) < red(&near, 11, 8) && red(&near, 11, 8) < red(&near, 15, 8));
    // A surface that receives no shadows keeps its ambient light.
    s.materials[0].receives_shadows = false;
    assert_eq!(red(&at(&s, 40.0), 8, 8), open);
}

#[test]
fn light_passes_through_the_holes_of_a_masked_caster() {
    let mut s = shadowed_wall(vec![light(0)]);
    // The caster's left half is a hole.
    let mask = texture(&mut s, 2, 1, (1, 1), |x, _| [1.0, 1.0, 1.0, x as f32]);
    s.materials[1] = Material { tex_base: mask, alpha_mode: 1, ..s.materials[1] };
    for (v, u) in s.vertices[4..].iter_mut().zip([0.0, 1.0, 1.0, 0.0]) {
        v.uv = [u, 0.5];
    }
    let t = trace(&s, &one_sample());
    assert!(red(&t, 6, 8) > 0.0);
    assert_eq!(red(&t, 9, 8), 0.0);
}

#[test]
fn a_shadows_only_surface_shows_only_its_shadow() {
    let mut s = shadowed_wall(vec![Light { shadow_darkness: 0.5, ..light(0) }]);
    s.materials[0].shadows_only = true;
    s.opaque_count = 0;
    let t = trace(&s, &one_sample());
    assert_eq!(t.color[8 * 16 + 8], [0.0, 0.0, 0.0, 0.5]);
    assert_eq!(t.color[0], [0.0; 4]);
    assert!(t.depth.iter().all(|d| d.is_infinite()));
}

#[test]
fn transparent_surfaces_blend_by_distance_in_any_order() {
    let (red, blue) = ([1.0, 0.0, 0.0, 0.5], [0.0, 0.0, 1.0, 0.25]);
    let full = [0.0, 0.0, 16.0, 16.0];
    let floor = (full, 100.0, [0.0, 1.0, 0.0, 1.0]);
    let hidden = (full, 200.0, red);
    let sorted = quad_scene(16, 16, &[floor, hidden, (full, 50.0, red), (full, 20.0, blue)]);
    let mixed = quad_scene(16, 16, &[floor, (full, 20.0, blue), hidden, (full, 50.0, red)]);
    let expected = try_render(&sorted, &Limits::default()).unwrap();
    for s in [sorted, mixed] {
        let t = trace(&s, &one_sample());
        // The quads' diagonals run through pixel centers, where a ray meets both triangles.
        for (i, (a, b)) in t.color.iter().zip(&expected.color).enumerate() {
            assert!(close(*a, *b, 1e-6), "pixel {i}: {a:?} for {b:?}");
        }
        assert_eq!(t.depth, expected.depth);
    }
}

#[test]
fn coincident_transparent_surfaces_all_blend() {
    let full = [0.0, 0.0, 16.0, 16.0];
    let sheet = (full, 50.0, [1.0, 1.0, 1.0, 0.5]);
    let t = trace(&quad_scene(16, 16, &[sheet, sheet, sheet]), &one_sample());
    for (i, c) in t.color.iter().enumerate() {
        assert!((c[3] - 0.875).abs() < 1e-6, "pixel {i}: {c:?}");
    }
}

#[test]
fn a_discarded_surface_shows_what_is_behind_it() {
    let full = [0.0, 0.0, 16.0, 16.0];
    let mut s = quad_scene(16, 16, &[(full, 100.0, WHITE), (full, 50.0, WHITE)]);
    s.materials[1].alpha_mode = 1;
    s.materials[1].base[3] = 0.0;
    let t = trace(&s, &one_sample());
    assert!(t.color.iter().all(|c| *c == WHITE));
    assert!(t.depth.iter().all(|d| (d - 100.0).abs() < 1e-3));
}

#[test]
fn a_stack_of_opaque_holes_takes_one_traversal() {
    let layers = 200;
    let full = [0.0, 0.0, 1.0, 1.0];
    let floor = (full, (layers + 1) as f32, WHITE);
    let quads: Vec<_> = std::iter::once(floor).chain((1..=layers).map(|z| (full, z as f32, WHITE))).collect();
    let mut s = quad_scene(1, 1, &quads);
    for m in &mut s.materials[1..] {
        m.alpha_mode = 1;
        m.base[3] = 0.0;
    }
    // One ray, at most two boxes per triangle, and one test per triangle.
    let max = 1 + 3 * (s.indices.len() / 3) as u64;
    let t = try_ray_trace(&s, &one_sample(), &limits(|l| l.max_ray_work = max), &|_, _| true).unwrap();
    assert_eq!(t, trace(&quad_scene(1, 1, &[floor]), &one_sample()));
}

#[test]
fn surfaces_on_the_near_and_far_planes_are_drawn_and_those_past_them_are_not() {
    // `quad_scene` sees depths 0 to 1000.
    for (z, seen) in [(-1.0, false), (0.0, true), (1000.0, true), (1001.0, false)] {
        let s = quad_scene(4, 4, &[([0.0, 0.0, 4.0, 4.0], z, WHITE)]);
        let t = trace(&s, &one_sample());
        assert_eq!(t.color[5][3] == 1.0, seen, "depth {z}");
    }
}

#[test]
fn more_samples_smooth_an_edge() {
    let s = quad_scene(4, 4, &[([0.0, 0.0, 1.5, 4.0], 50.0, WHITE)]);
    for samples in [16, 20] {
        let t = trace(&s, &options(|o| o.samples = samples));
        assert_eq!(t.color[4], WHITE);
        assert!((t.color[5][3] - 0.5).abs() < 0.1, "{samples} samples: {:?}", t.color[5]);
        assert_eq!(t.color[6], [0.0; 4]);
        assert!((t.depth[5] - 50.0).abs() < 1e-3, "samples that miss do not count: {}", t.depth[5]);
    }
}

#[test]
fn options_out_of_range_are_errors() {
    let s = quad_scene(4, 4, &[]);
    let bad = |f: fn(&mut RayTraceOptions)| try_ray_trace(&s, &options(f), &Limits::default(), &|_, _| true).err();
    assert_eq!(bad(|o| o.samples = 0), Some(RenderError::BadRayTraceOption("samples")));
    assert_eq!(bad(|o| o.samples = 4097), Some(RenderError::BadRayTraceOption("samples")));
    assert_eq!(bad(|o| o.light_radius = -1.0), Some(RenderError::BadRayTraceOption("light_radius")));
    assert_eq!(bad(|o| o.light_angle = 1.6), Some(RenderError::BadRayTraceOption("light_angle")));
    assert_eq!(bad(|o| o.light_angle = f32::NAN), Some(RenderError::BadRayTraceOption("light_angle")));
    assert_eq!(bad(|o| o.ambient_distance = f32::INFINITY), Some(RenderError::BadRayTraceOption("ambient_distance")));
}

#[test]
fn a_camera_that_cannot_be_inverted_is_an_error_only_when_it_sees_something() {
    let run = |s: &Scene| try_ray_trace(s, &one_sample(), &Limits::default(), &|_, _| true);
    let mut s = quad_scene(4, 4, &[([0.0, 0.0, 4.0, 4.0], 50.0, WHITE)]);
    s.clip[1] = s.clip[0];
    assert_eq!(run(&s).err(), Some(RenderError::BadTransform));
    s.materials[0].visible = false;
    assert!(run(&s).unwrap().color.iter().all(|c| *c == [0.0; 4]));
}

#[test]
fn progress_counts_every_camera_ray_and_can_stop_the_render() {
    let s = shadowed_wall(vec![light(0)]);
    let o = options(|o| o.samples = 100);
    let most = AtomicU64::new(0);
    let watch = |done: u64, total: u64| {
        assert_eq!(total, 16 * 16 * 100);
        most.fetch_max(done, Ordering::Relaxed);
        true
    };
    try_ray_trace(&s, &o, &Limits::default(), &watch).unwrap();
    assert_eq!(most.into_inner(), 16 * 16 * 100);
    // Stopped before the first ray, and part way through.
    assert_eq!(try_ray_trace(&s, &o, &Limits::default(), &|_, _| false).err(), Some(RenderError::Canceled));
    assert_eq!(try_ray_trace(&s, &o, &Limits::default(), &|done, _| done == 0).err(), Some(RenderError::Canceled));
}

#[test]
fn rays_over_the_work_limit_are_an_error() {
    let s = shadowed_wall(vec![light(0)]);
    let run = |max: u64| try_ray_trace(&s, &one_sample(), &limits(|l| l.max_ray_work = max), &|_, _| true);
    // Too few for the camera rays, and enough for those but not for the shadow rays.
    assert_eq!(run(255).err(), Some(RenderError::TooMuchWork { needed: 256, limit: 255 }));
    assert!(matches!(run(256), Err(RenderError::TooMuchWork { needed, limit: 256 }) if needed > 256));
    assert!(run(1 << 20).is_ok());
}

#[test]
fn triangles_that_a_ray_misses_count_as_work() {
    // The box of each triangle covers the picture, and no triangle covers a pixel.
    let mut s = quad_scene(4, 4, &[([0.0, 0.0, 4.0, 4.0], 50.0, WHITE); 100]);
    for corners in s.vertices.as_chunks_mut::<4>().0 {
        corners[0].pos = [-40.0, 40.0, 50.0];
        corners[1].pos = [40.0, -40.0, 50.0];
        corners[2].pos = [-40.0, -40.0, 50.0];
        corners[3].pos = [-40.0, -40.0, 50.0];
    }
    let run = |max: u64| try_ray_trace(&s, &one_sample(), &limits(|l| l.max_ray_work = max), &|_, _| true);
    assert!(run(1 << 20).unwrap().color.iter().all(|c| *c == [0.0; 4]));
    assert!(matches!(run(100), Err(RenderError::TooMuchWork { .. })));
}

#[test]
fn coincident_transparent_quads_with_crossing_diagonals_both_blend() {
    let sheet = ([0.0, 0.0, 16.0, 16.0], 50.0, [1.0, 1.0, 1.0, 0.5]);
    let mut s = quad_scene(16, 16, &[sheet, sheet]);
    // The second quad starts at its next corner, which moves its diagonal to the other two.
    s.vertices[4..].rotate_left(1);
    for (i, c) in trace(&s, &one_sample()).color.iter().enumerate() {
        assert!((c[3] - 0.75).abs() < 1e-6, "pixel {i}: {c:?}");
    }
}

#[test]
fn a_transparent_surface_just_in_front_of_an_opaque_one_is_drawn() {
    let full = [0.0, 0.0, 4.0, 4.0];
    let s = quad_scene(4, 4, &[(full, 1.0, WHITE), (full, 1.0 - 1.0 / (1 << 21) as f32, [0.0, 0.0, 0.0, 0.5])]);
    for (i, c) in trace(&s, &one_sample()).color.iter().enumerate() {
        assert!(close(*c, [0.5, 0.5, 0.5, 1.0], 1e-6), "pixel {i}: {c:?}");
    }
}

#[test]
fn transparency_at_the_opaque_floor_depends_on_the_surface_plane() {
    let span = (1u64 << 40) as f32;
    let wide = [-span, -span, span, span];
    let glass = [0.0, 0.0, 0.0, 0.5];
    let mut s = quad_scene(4, 4, &[(wide, 1.0, WHITE), (wide, 1.0 - 1.0 / (1 << 22) as f32, glass)]);
    s.clip[0] = [1.0 / span, 0.0, 0.0, 0.0];
    s.clip[1] = [0.0, -1.0 / span, 0.0, 0.0];
    let blended = trace(&s, &one_sample());
    s.materials[1].visible = false;
    let floor = trace(&s, &one_sample());
    for (blended, floor) in blended.color.into_iter().zip(floor.color) {
        assert!(floor[0] > 0.0);
        assert!(close(blended, [0.5 * floor[0], 0.5 * floor[1], 0.5 * floor[2], floor[3]], 1e-6));
    }

    let full = [0.0, 0.0, 8.0, 8.0];
    let mut s = quad_scene(8, 8, &[(full, 0.0, WHITE), (full, 0.0, glass)]);
    for quad in s.vertices.as_chunks_mut::<4>().0 {
        for (v, z) in quad.iter_mut().zip([12.25, 18.75, 22.5, 16.0]) {
            v.pos[2] = z;
        }
    }
    s.vertices[4..].rotate_left(1);
    let coplanar = trace(&s, &one_sample());
    s.materials[1].visible = false;
    let floor = trace(&s, &one_sample());
    assert!(floor.color.iter().all(|c| c[3] > 0.0));
    assert_eq!(coplanar.color, floor.color);
}

#[test]
fn a_transparent_triangle_with_a_far_corner_is_drawn_just_in_front_of_an_opaque_surface() {
    let (far, step) = ((1u64 << 30) as f32, 1.0 / (1 << 20) as f32);
    let square = [-1.0, -1.0, 1.0, 1.0];
    // The camera's one ray runs along the z axis. It meets the triangle a step before the square.
    let mut corners = [[-1.0, -1.0, -step], [far, -1.0, far], [-1.0, 1.0, -step]];
    for _ in 0..3 {
        corners.rotate_left(1);
        let mut s = quad_scene(1, 1, &[(square, 1.0, WHITE), (square, 1.0, [0.0, 0.0, 0.0, 0.5])]);
        s.clip[0] = [1.0, 0.0, 0.0, 0.0];
        s.clip[1] = [0.0, -1.0, 0.0, 0.0];
        // The quad's second triangle has no area.
        for (v, pos) in s.vertices[4..].iter_mut().zip([corners[0], corners[1], corners[2], corners[0]]) {
            v.pos = pos;
        }
        let t = trace(&s, &one_sample());
        assert!(close(t.color[0], [0.5, 0.5, 0.5, 1.0], 1e-6), "{corners:?}: {:?}", t.color[0]);
    }
}

#[test]
fn a_transparent_surface_is_drawn_just_in_front_of_an_opaque_triangle_with_two_far_corners() {
    let (far, step) = ((1u64 << 30) as f32, 1.0 / (1 << 20) as f32);
    // The camera's one ray runs along the z axis. It meets the square a step before the opaque
    // triangle, whose far corners are on both sides of the square's plane.
    let mut corners = [[-far, -1.0, -far], [far, -1.0, far], [0.0, 1.0, 2.0]];
    for _ in 0..3 {
        corners.rotate_left(1);
        let square = [-4.0, -4.0, 4.0, 4.0];
        let mut s = quad_scene(1, 1, &[(square, 1.0, WHITE), (square, 1.0 - step, [0.0, 0.0, 0.0, 0.5])]);
        s.clip[0] = [1.0, 0.0, 0.0, 0.0];
        s.clip[1] = [0.0, -1.0, 0.0, 0.0];
        // The first quad's second triangle has no area.
        for (v, pos) in s.vertices[..4].iter_mut().zip([corners[0], corners[1], corners[2], corners[0]]) {
            v.pos = pos;
        }
        let t = trace(&s, &one_sample());
        assert!(close(t.color[0], [0.5, 0.5, 0.5, 1.0], 1e-6), "{corners:?}: {:?}", t.color[0]);
    }
}

#[test]
fn a_camera_with_everything_behind_it_sees_nothing() {
    // Every clip coordinate negated: the same rays, with a negative w at every point.
    let mut s = quad_scene(4, 4, &[([0.0, 0.0, 4.0, 4.0], 50.0, WHITE)]);
    s.clip = s.clip.map(|row| row.map(|x| -x));
    assert_eq!(trace(&s, &one_sample()).color, try_render(&s, &Limits::default()).unwrap().color);
    assert!(trace(&s, &one_sample()).color.iter().all(|c| *c == [0.0; 4]));
}

#[test]
fn a_small_quad_far_from_a_far_caster_is_drawn() {
    // Coordinates a quarter of a billion from the origin on both sides, where `f32` steps are 32.
    let far = (1 << 28) as f32;
    let mut s = quad_scene(2, 2, &[([0.0, 0.0, 2.0, 2.0], far, WHITE), ([0.0, 0.0, 2.0, 2.0], -far, WHITE)]);
    s.clip[2] = [0.0, 0.0, -0.25 / far, 0.5];
    s.materials[1].visible = false;
    s.materials[1].casts_shadows = true;
    assert!(trace(&s, &one_sample()).color.iter().all(|c| *c == WHITE));
}

#[test]
fn a_long_view_keeps_its_near_plane_and_the_order_of_close_surfaces() {
    // Depths 0 to a billion, where one `f32` step of the clip depth is about 60.
    let full = [0.0, 0.0, 4.0, 4.0];
    let long = |quads: &[([f32; 4], f32, [f32; 4])]| {
        let mut s = quad_scene(4, 4, quads);
        s.clip[2][2] = -1e-9;
        trace(&s, &one_sample()).color[5]
    };
    assert_eq!(long(&[(full, -500.0, WHITE)]), [0.0; 4]);
    assert_eq!(long(&[(full, 0.0, WHITE)]), WHITE);
    let glass = long(&[(full, 1.0, WHITE), (full, 0.99999, [0.0, 0.0, 0.0, 0.5])]);
    assert!(close(glass, [0.5, 0.5, 0.5, 1.0], 1e-6), "{glass:?}");
}

#[test]
fn a_surface_far_along_its_normal_keeps_the_shadow_of_a_near_caster() {
    // The wall at depth 2^20, where `f32` steps are 1/8, and a caster half a unit in front of it.
    let far = 1_048_576.0;
    let mut s = shadowed_wall(vec![light(0)]);
    for (i, v) in s.vertices.iter_mut().enumerate() {
        v.pos[2] = if i < 4 { far } else { far - 0.5 };
    }
    s.clip[2] = [0.0, 0.0, -0.5 / far, 1.0];
    let t = trace(&s, &one_sample());
    assert_eq!(red(&t, 8, 8), 0.0);
    assert!(red(&t, 0, 0) > 0.0);
}

#[test]
fn a_surface_far_from_the_origin_keeps_the_shadow_of_a_near_caster() {
    // The wall and a caster one unit in front of it, a million units along x.
    let far = 1_048_576.0;
    let mut s = shadowed_wall(vec![light(0)]);
    for v in &mut s.vertices {
        v.pos[0] += far;
    }
    for v in &mut s.vertices[4..] {
        v.pos[2] = 99.0;
    }
    for row in &mut s.clip {
        row[3] -= row[0] * far;
    }
    let t = trace(&s, &one_sample());
    assert_eq!(red(&t, 8, 8), 0.0);
    assert!(red(&t, 0, 0) > 0.0);
}

#[test]
fn an_orthographic_view_far_from_the_origin_keeps_subunit_pixel_offsets() {
    let far = (1 << 24) as f32;
    let mut s = quad_scene(4, 2, &[([far, 0.0, far.next_up(), 2.0], 50.0, WHITE)]);
    s.clip[0] = [1.0, 0.0, 0.0, -far];
    let t = trace(&s, &one_sample());
    for row in t.color.chunks_exact(s.width as usize) {
        let (left, right) = row.split_at(row.len() / 2);
        assert!(left.iter().all(|c| c[3] == 0.0));
        assert!(right.iter().all(|c| *c == WHITE));
    }
}

#[test]
fn a_distant_invisible_caster_preserves_a_nearby_quad() {
    let far = (1 << 28) as f32;
    let mut s = quad_scene(4, 4, &[([1.0, 0.0, 2.0, 4.0], 50.0, WHITE), ([far, 0.0, far + 64.0, 4.0], 50.0, WHITE)]);
    s.materials[1].visible = false;
    s.materials[1].casts_shadows = true;
    let raster = try_render(&s, &Limits::default()).unwrap();
    let ray = trace(&s, &one_sample());
    assert!(raster.color.iter().any(|c| c[3] > 0.0));
    assert_eq!(ray.color, raster.color);
}

#[test]
fn a_caster_just_past_a_point_light_leaves_it_unblocked() {
    let full = [-1.0, -1.0, 1.0, 1.0];
    // Both distances from the wall round up to the same f32.
    let step = 1.0f32.next_up() - 1.0;
    let light_z = -0.75 * step;
    let mut s = quad_scene(1, 1, &[(full, 1.0, WHITE), (full, -0.875 * step, WHITE)]);
    s.clip[0][3] = 0.0;
    s.clip[1][3] = 0.0;
    s.materials[0].unlit = false;
    s.materials[1].visible = false;
    s.materials[1].casts_shadows = true;
    s.lights = vec![Light { pos: [0.0, 0.0, light_z], ..light(2) }];
    let past = trace(&s, &one_sample());
    for v in &mut s.vertices[4..] {
        v.pos[2] = -0.625 * step;
    }
    let before = trace(&s, &one_sample());
    s.lights[0].shadow = -1;
    let open = trace(&s, &one_sample());
    assert_eq!(past.color, open.color);
    assert!(red(&before, 0, 0) < red(&past, 0, 0));
}

#[test]
fn a_slanted_shadow_ray_stops_at_the_point_light() {
    let full = [-1.0, -1.0, 1.0, 1.0];
    let mut s = quad_scene(1, 1, &[(full, 1.0, WHITE), (full, -5e-9, WHITE)]);
    s.clip[0][3] = 0.0;
    s.clip[1][3] = 0.0;
    s.materials[0].unlit = false;
    s.materials[1].visible = false;
    s.materials[1].casts_shadows = true;
    s.lights = vec![Light { pos: [0.75, 0.0, 0.0], ..light(2) }];
    let past = trace(&s, &one_sample());
    // In front of the light by more than the rounding of the ray's direction to f32.
    for v in &mut s.vertices[4..] {
        v.pos[2] = 1e-6;
    }
    let before = trace(&s, &one_sample());
    s.lights[0].shadow = -1;
    let open = trace(&s, &one_sample());
    assert_eq!(past.color, open.color);
    assert!(red(&before, 0, 0) < red(&open, 0, 0));
}

#[test]
fn a_small_caster_shades_the_hit_on_a_wide_ground_quad() {
    let span = (1 << 25) as f32;
    let mut s = quad_scene(2, 2, &[([-span, -span, span, span], 2.0, WHITE), ([0.25, 1.25, 0.75, 1.75], 1.0, WHITE)]);
    s.materials[0].unlit = false;
    s.materials[1].visible = false;
    s.materials[1].casts_shadows = true;
    s.lights = vec![light(0)];
    let shaded = trace(&s, &one_sample());
    s.lights[0].shadow = -1;
    let open = trace(&s, &one_sample());
    assert!(red(&shaded, 0, 1) < red(&open, 0, 1));
    assert_eq!(red(&shaded, 1, 1), red(&open, 1, 1));
}
