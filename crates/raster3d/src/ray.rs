//! The ray tracer: camera rays through the scene's triangles, and one ray per sample to each light.
//!
//! A pixel's camera rays find the nearest surviving opaque surface and then the transparent
//! surfaces in front of it, nearest first, so the transparent triangles need no order. Each surface
//! is shaded as the rasterizer shades it, except that rays decide which light reaches it: a ray
//! toward a point on the light's disc, one toward the environment's dominant region and one over
//! the hemisphere for the ambient light. The rays of a pixel's samples spread over the disc and
//! the hemisphere, so more samples give smoother soft shadows.
//!
//! The sample positions, the disc and hemisphere rays and the layered walk are adapted from
//! MaterialCraft's CPU view renderer (see the README's origin section).

use std::cell::Cell;
use std::f64::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use craft_mesh_ops::glam::{DVec3, Vec3};
use craft_mesh_ops::{Bvh, MAX_BVH_TRIANGLES, WideHit, plane_order, signed_volume};

use crate::raster::{Target, bad_pixel, camera_depth, clip_positions, fragment};
use crate::scene::{EnvInfo, Light, Material, Scene, sum_of_products, validate, validate_passes};
use crate::shade::{Frag, Shadows, shade, surface};
use crate::shadow::{blocks_light, casts};
use crate::{Limits, RenderError, filled, for_each_chunk_pair, try_with_capacity};

/// The most camera rays per pixel, [`RayTraceOptions::samples`].
pub const MAX_RAY_SAMPLES: u32 = 4096;

/// How [`try_ray_trace`] samples a scene.
/// `#[non_exhaustive]`: start from [`RayTraceOptions::default`] and set the fields you change.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct RayTraceOptions {
    /// Camera rays per raster pixel, 1 to [`MAX_RAY_SAMPLES`]. A single ray goes through the pixel's
    /// center, and a square count fills a grid. Default 16.
    pub samples: u32,
    /// The radius of the disc that a point or spot light shines from, in world units, 0 or more.
    /// A larger disc gives softer shadows, and 0 gives sharp ones. Default 0.
    pub light_radius: f32,
    /// The angle in radians between the middle and the edge of the disc that a parallel light or
    /// the environment's dominant region covers in the sky, 0 or more and below π/2. Default 0,
    /// which gives sharp shadows.
    pub light_angle: f32,
    /// How far, in world units, a shadow caster near a surface keeps ambient and environment light
    /// from it, 0 or more. Default 0: casters do not darken these lights.
    pub ambient_distance: f32,
    /// Chooses the pattern of the soft shadow and ambient rays. Default 0.
    pub seed: u32,
}

impl Default for RayTraceOptions {
    fn default() -> Self {
        RayTraceOptions { samples: 16, light_radius: 0.0, light_angle: 0.0, ambient_distance: 0.0, seed: 0 }
    }
}

impl RayTraceOptions {
    fn check(&self) -> Result<(), RenderError> {
        let length = |v: f32| v.is_finite() && v >= 0.0;
        let bad = if !(1..=MAX_RAY_SAMPLES).contains(&self.samples) {
            "samples"
        } else if !length(self.light_radius) {
            "light_radius"
        } else if !(0.0..std::f32::consts::FRAC_PI_2).contains(&self.light_angle) {
            "light_angle"
        } else if !length(self.ambient_distance) {
            "ambient_distance"
        } else {
            return Ok(());
        };
        Err(RenderError::BadRayTraceOption(bad))
    }
}

/// Pixels per unit of threaded work.
const CHUNK: usize = 256;

/// Work a thread does between two looks at the limit and the progress callback.
const STEP: u64 = 1 << 14;

/// A barycentric weight up to this can be 0 before rounding, which puts the hit on the edge.
const NEAR_EDGE: f64 = 1e-6;

/// How far a camera ray starts before the near plane and ends past the far one, relative to the
/// coordinates there: more than the rounding of its start to `f32`.
const PAST: f64 = 8.0 * f32::EPSILON as f64;

/// Bound on the rounding error of a sum of barycentric weights times signed volumes, relative to the
/// sum of their sizes. A volume, an edge function and the sum of a hit's edge functions are each off
/// by at most 2^-26 of their size.
const SUM_ERROR: f64 = 1.0 / (1u64 << 24) as f64;

/// Render the scene at its raster size with rays.
///
/// The result is a [`Target`] as [`crate::try_render`] gives it, with these differences:
///
/// - Each pixel is the mean of [`RayTraceOptions::samples`] camera rays spread over it, so
///   [`Scene::ssaa`] can stay at 1. Its depth is the mean depth of the nearest opaque surfaces the
///   rays found, infinity where none did.
/// - Shadows come from rays, for every light and environment light whose `shadow` is 0 or more.
///   [`crate::try_shadow_maps`] is not needed and the maps are not read. Triangles whose material
///   casts shadows block light, with the alpha tests of the shadow maps, and `shadow_darkness`
///   applies as before. The options give the size of the lights in place of `shadow_diffusion`.
/// - The transparent triangles can be in any order: each ray blends them by distance. Those that lie
///   on one another blend in no set order.
/// - Surfaces reflect the environment image and do not reflect one another, and light that bounces
///   from one surface to another is not included.
///
/// `progress` gets the number of camera rays finished and their total, first `(0, total)`. The
/// render stops with [`RenderError::Canceled`] when it returns false. It is called at least once per
/// 256 pixels, and not while the triangle tree is built. With the `parallel` feature several threads
/// call it, so the counts can arrive out of order.
///
/// The same scene, options and target platform give the same image, with or without the `parallel`
/// feature.
///
/// The scene is checked as [`crate::try_render`] checks it, except for missing shadow maps. An
/// option out of range is [`RenderError::BadRayTraceOption`], and a clip transform that cannot be
/// inverted is [`RenderError::BadTransform`] when the scene has a visible triangle.
/// [`Limits::max_ray_work`] bounds the rays, the boxes of the triangle tree they open and the
/// triangles they are tested on: more camera rays than that are an error before the target is
/// allocated.
pub fn try_ray_trace(
    s: &Scene,
    options: &RayTraceOptions,
    limits: &Limits,
    progress: &(dyn Fn(u64, u64) -> bool + Sync),
) -> Result<Target, RenderError> {
    options.check()?;
    let pixels = validate(s, limits)?;
    validate_passes(s)?;
    let total = (pixels as u64).saturating_mul(u64::from(options.samples));
    let limit = limits.max_ray_work;
    if total > limit {
        return Err(RenderError::TooMuchWork { needed: total, limit });
    }
    if !progress(0, total) {
        return Err(RenderError::Canceled);
    }
    let tracer = Tracer::new(s, options)?;
    let shared = Shared { spent: AtomicU64::new(0), done: AtomicU64::new(0), stopped: AtomicBool::new(false), limit, total, progress };
    let mut t = Target { width: s.width, height: s.height, color: filled(pixels, [0.0; 4])?, depth: filled(pixels, f32::INFINITY)? };
    let width = s.width as usize;
    for_each_chunk_pair(&mut t.color, &mut t.depth, CHUNK, |chunk, colors, depths| {
        let meter = Meter::new(&shared);
        let mut passed = Vec::new();
        for (k, (color, depth)) in colors.iter_mut().zip(depths).enumerate() {
            let i = chunk * CHUNK + k;
            (*color, *depth) = tracer.pixel(i % width, i / width, &meter, &mut passed)?;
        }
        meter.report()
    })?;
    match bad_pixel(&t) {
        Some(i) => Err(RenderError::BadPixel(i)),
        None => Ok(t),
    }
}

/// What the threads of one render share.
struct Shared<'a> {
    /// Work counted so far, and its limit.
    spent: AtomicU64,
    limit: u64,
    /// Camera rays finished, and their total.
    done: AtomicU64,
    total: u64,
    stopped: AtomicBool,
    progress: &'a (dyn Fn(u64, u64) -> bool + Sync),
}

/// One thread's count of work and camera rays since it last added them to the shared counts.
struct Meter<'a> {
    shared: &'a Shared<'a>,
    /// The shared work count when this thread last read it.
    seen: Cell<u64>,
    work: Cell<u64>,
    rays: Cell<u64>,
}

impl<'a> Meter<'a> {
    fn new(shared: &'a Shared<'a>) -> Self {
        Meter { shared, seen: Cell::new(shared.spent.load(Ordering::Relaxed)), work: Cell::new(0), rays: Cell::new(0) }
    }

    fn charge(&self, work: u64) {
        self.work.set(self.work.get().saturating_add(work));
    }

    /// The work of this thread and of the others when it last read their count.
    fn total(&self) -> u64 {
        self.seen.get().saturating_add(self.work.get())
    }

    /// Counts a box of the triangle tree with `triangles` in it, and whether the ray may go on. When
    /// it may not, the next [`Meter::check`] fails.
    fn open_box(&self, triangles: u32) -> bool {
        self.charge(1 + u64::from(triangles));
        self.check().is_ok()
    }

    /// Fails when the work is over the limit or the render was canceled, and reports once a [`STEP`]
    /// of work is done.
    fn check(&self) -> Result<(), RenderError> {
        if self.work.get() >= STEP || self.total() > self.shared.limit {
            return self.report();
        }
        if self.shared.stopped.load(Ordering::Relaxed) { Err(RenderError::Canceled) } else { Ok(()) }
    }

    /// Adds this thread's counts to the shared ones and calls the progress callback.
    fn report(&self) -> Result<(), RenderError> {
        let (shared, work, rays) = (self.shared, self.work.take(), self.rays.take());
        let spent = shared.spent.fetch_add(work, Ordering::Relaxed).saturating_add(work);
        self.seen.set(spent);
        if spent > shared.limit {
            return Err(RenderError::TooMuchWork { needed: spent, limit: shared.limit });
        }
        let done = shared.done.fetch_add(rays, Ordering::Relaxed) + rays;
        if shared.stopped.load(Ordering::Relaxed) {
            return Err(RenderError::Canceled);
        }
        if !(shared.progress)(done, shared.total) {
            shared.stopped.store(true, Ordering::Relaxed);
            return Err(RenderError::Canceled);
        }
        Ok(())
    }
}

/// A ray from the camera, its direction of unit length, up to the distance `reach`.
struct Ray {
    origin: Vec3,
    dir: Vec3,
    reach: f32,
}

/// The camera's rays: the clip transform inverted, up to a factor.
struct CameraRays {
    /// Clip → world, up to a factor.
    world: [[f64; 4]; 4],
    shift: DVec3,
    /// A sphere around the visible triangles in ray space. Rays start in front of it to keep
    /// their origins close to the triangles.
    center: DVec3,
    radius: f64,
}

impl CameraRays {
    /// The rays of a clip transform for triangles inside a box, or `None` when the transform cannot
    /// be inverted.
    fn new(clip: &[[f32; 4]; 4], lo: DVec3, hi: DVec3, shift: Vec3) -> Option<Self> {
        let m = clip.map(|row| row.map(f64::from));
        let mut world = [[0.0; 4]; 4];
        // The adjugate: entry (c, r) is the signed minor of row r and column c.
        let mut size = [0.0f64; 4];
        for (c, (column, size)) in world.iter_mut().zip(&mut size).enumerate() {
            for (r, entry) in column.iter_mut().enumerate() {
                let (minor, magnitude) = minor(&m, r, c);
                *entry = if (r + c) % 2 == 0 { minor } else { -minor };
                if r == 0 {
                    *size = magnitude * m[0][c].abs();
                }
            }
        }
        let det: f64 = (0..4).map(|c| m[0][c] * world[c][0]).sum();
        // A determinant within its own rounding error counts as 0.
        if !det.is_finite() || det.abs() <= 1e-14 * size.iter().sum::<f64>() {
            return None;
        }
        let largest = world.iter().flatten().fold(0.0f64, |a, x| a.max(x.abs()));
        if !largest.is_normal() {
            return None;
        }
        let world = world.map(|row| row.map(|x| x / largest));
        let shift = shift.as_dvec3();
        Some(CameraRays { world, shift, center: (lo + hi) * 0.5 - shift, radius: (hi - lo).length() * 0.5 })
    }

    /// The ray through a point in normalized device coordinates, from the near plane to the far one,
    /// or `None` where the camera sees nothing.
    fn ray(&self, x: f64, y: f64) -> Option<Ray> {
        let at = |z: f64| {
            let p = self.world.map(|r| r[0] * x + r[1] * y + r[2] * z + r[3]);
            (DVec3::new(p[0], p[1], p[2]), p[3])
        };
        // Homogeneous points on the near plane (depth 1) and the far one (depth 0), which may be at
        // infinity.
        let ((near, near_w), (far, far_w)) = (at(1.0), at(0.0));
        let origin = near / near_w;
        let dir = (far * near_w - near * far_w).try_normalize()?;
        let reach = if far_w * near_w > 0.0 { (far / far_w - origin).length() } else { f64::INFINITY };
        let origin = origin - self.shift;
        // A surface on the near or the far plane is drawn, so the ray starts and ends a little past
        // them, and `Tracer::in_view` leaves out what is outside. The sphere is grown for the rounding
        // of its own center and radius, and of the ray's start near it.
        let depth = if reach.is_finite() { reach } else { 0.0 };
        let past = PAST * origin.abs().max_element().max(self.radius).max(depth);
        let grown = self.radius * 1.001 + PAST * (self.center.abs().max_element() + self.radius);
        let start = ((self.center - origin).dot(dir) - grown).max(-past);
        let ray = Ray { origin: (origin + dir * start).as_vec3(), dir: dir.as_vec3(), reach: (reach - start + past) as f32 };
        (ray.origin.is_finite() && ray.reach > 0.0).then_some(ray)
    }
}

/// The determinant of `m` without row `r` and column `c`, and the sum of its terms' magnitudes.
fn minor(m: &[[f64; 4]; 4], r: usize, c: usize) -> (f64, f64) {
    let pick = |skip: usize| [0, 1, 2].map(|i| if i < skip { i } else { i + 1 });
    let (rows, cols) = (pick(r), pick(c));
    let a = |i: usize, j: usize| m[rows[i]][cols[j]];
    let terms = [
        a(0, 0) * a(1, 1) * a(2, 2),
        a(0, 1) * a(1, 2) * a(2, 0),
        a(0, 2) * a(1, 0) * a(2, 1),
        -a(0, 2) * a(1, 1) * a(2, 0),
        -a(0, 1) * a(1, 0) * a(2, 2),
        -a(0, 0) * a(1, 2) * a(2, 1),
    ];
    (terms.iter().sum(), terms.iter().map(|t| t.abs()).sum())
}

/// A surface that a camera ray has gone through.
struct Passed {
    t: f64,
    tri: u32,
}

/// Adds a hit to the surfaces a ray has gone through.
fn pass(passed: &mut Vec<Passed>, hit: &WideHit) -> Result<(), RenderError> {
    passed.try_reserve(1).map_err(|_| RenderError::OutOfMemory)?;
    passed.push(Passed { t: hit.t, tri: hit.tri });
    Ok(())
}

/// A point rounded to `f32` on the side of it that `normal` points to.
fn round_out(p: DVec3, normal: DVec3) -> Vec3 {
    let axis = |p: f64, n: f64| {
        let nearest = p as f32;
        if n > 0.0 && f64::from(nearest) < p {
            nearest.next_up()
        } else if n < 0.0 && f64::from(nearest) > p {
            nearest.next_down()
        } else {
            nearest
        }
    };
    Vec3::new(axis(p.x, normal.x), axis(p.y, normal.y), axis(p.z, normal.z))
}

/// The hit point, preserving coordinates shared by all three corners.
fn hit_point([a, b, c]: [DVec3; 3], hit: &WideHit) -> DVec3 {
    a + (b - a) * hit.u + (c - a) * hit.v
}

/// Whether a triangle that the ray meets before its hit on the floor triangle, within rounding
/// error, is apart from the floor there: its plane does not hold the hit. The corners are `f32`
/// values.
///
/// The hit's signed distance from the plane is the weighted sum of the floor corners' distances.
/// Those are exactly 0 for a floor in the plane. Distances on both sides of the plane can cancel to
/// a sum within its rounding error, and then the exact order of the two planes along the ray
/// decides.
fn off_floor(ray: &Ray, triangle: [DVec3; 3], floor: [DVec3; 3], hit: &WideHit) -> bool {
    let (triangle, floor) = (triangle.map(|p| p.as_vec3()), floor.map(|p| p.as_vec3()));
    let (mut sum, mut size, mut held) = (0.0f64, 0.0f64, true);
    for (corner, weight) in floor.into_iter().zip([hit.w, hit.u, hit.v]) {
        let volume = signed_volume(triangle, corner);
        held &= weight == 0.0 || volume == 0.0;
        sum += weight * volume;
        size += (weight * volume).abs();
    }
    if held {
        return false;
    }
    // The smallest normal value covers products that underflow.
    sum.abs() > SUM_ERROR * size + f64::MIN_POSITIVE || plane_order(ray.origin, ray.dir, triangle, floor).is_some_and(|order| order.is_lt())
}

/// Fails when a scene has more triangles than the tree holds and can number.
fn check_bvh_triangle_count(count: usize) -> Result<(), RenderError> {
    if count > MAX_BVH_TRIANGLES {
        return Err(RenderError::TooManyTriangles { count: count as u64, limit: MAX_BVH_TRIANGLES as u64 });
    }
    Ok(())
}

/// A surface a ray stops at or goes through.
struct Surface {
    frag: Frag,
    tri: u32,
    /// The triangle's unit normal on the camera's side.
    face: DVec3,
    /// The point where rays from the surface start: on the triangle, or on the camera's side of it
    /// by less than the rounding to `f32`.
    origin: Vec3,
}

/// Which of a pixel's samples a ray belongs to.
#[derive(Clone, Copy)]
struct Sample {
    pixel: u64,
    index: u32,
}

/// A scene prepared for rays.
struct Tracer<'a> {
    s: &'a Scene,
    options: &'a RayTraceOptions,
    bvh: Bvh,
    /// The world position of the ray space origin.
    shift: Vec3,
    /// `None` when no triangle is visible.
    camera: Option<CameraRays>,
    /// The clip coordinates of the visible vertices, as the rasterizer computes them.
    clip: Vec<[f32; 4]>,
    /// Whether each material casts shadows.
    casts: Vec<bool>,
}

impl<'a> Tracer<'a> {
    fn new(s: &'a Scene, options: &'a RayTraceOptions) -> Result<Self, RenderError> {
        check_bvh_triangle_count(s.indices.len() / 3)?;
        let clip = clip_positions(s)?;
        let mut casting = try_with_capacity(s.materials.len())?;
        casting.extend(s.materials.iter().map(casts));
        let used = |ids: &[u32; 3], pick: &dyn Fn(usize) -> bool| pick(s.vertices[ids[0] as usize].material as usize);
        let corners = |ids: &[u32; 3]| ids.map(|i| Vec3::from(s.vertices[i as usize].pos).as_dvec3());
        let visible = |m: usize| s.materials[m].visible;
        let in_tree = |m: usize| visible(m) || casting[m];
        let indices = s.indices.as_chunks::<3>().0;
        let (mut lo, mut hi) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
        let (mut visible_lo, mut visible_hi) = (lo, hi);
        let tree_indices = indices.iter().filter(|ids| used(ids, &in_tree));
        for ids in tree_indices.clone() {
            let drawn = used(ids, &visible);
            for p in corners(ids) {
                (lo, hi) = (lo.min(p), hi.max(p));
                if drawn {
                    (visible_lo, visible_hi) = (visible_lo.min(p), visible_hi.max(p));
                }
            }
        }
        let center = (lo + hi) * 0.5;
        let mut shift = Vec3::ZERO;
        if center.abs().max_element() > (hi - lo).length() * 0.5 {
            let candidate = center.as_vec3();
            if tree_indices.flat_map(corners).all(|p| {
                let rebased = p - candidate.as_dvec3();
                rebased.as_vec3().as_dvec3() == rebased
            }) {
                shift = candidate;
            }
        }
        let camera = if visible_lo.is_finite() {
            Some(CameraRays::new(&s.clip, visible_lo, visible_hi, shift).ok_or(RenderError::BadTransform)?)
        } else {
            None
        };
        let triangles = indices
            .iter()
            .enumerate()
            .filter(|(_, ids)| camera.is_some() && used(ids, &in_tree))
            .map(|(i, ids)| (i as u32, corners(ids).map(|p| (p - shift.as_dvec3()).as_vec3())));
        let bvh = Bvh::try_from_triangles(triangles).map_err(|_| RenderError::OutOfMemory)?;
        Ok(Tracer { s, options, bvh, shift, camera, clip, casts: casting })
    }

    /// The color and depth of a pixel: the mean of its samples.
    fn pixel(&self, x: usize, y: usize, meter: &Meter<'_>, passed: &mut Vec<Passed>) -> Result<([f32; 4], f32), RenderError> {
        let samples = self.options.samples;
        let Some(camera) = &self.camera else {
            // Nothing is visible, and the rays count as done.
            meter.charge(u64::from(samples));
            meter.rays.set(meter.rays.get() + u64::from(samples));
            return Ok(([0.0; 4], f32::INFINITY));
        };
        let (width, height) = (f64::from(self.s.width), f64::from(self.s.height));
        let pixel = ((y as u64) << 32) | x as u64;
        let (mut color, mut depth, mut covered) = ([0.0f64; 4], 0.0f64, 0u32);
        for index in 0..samples {
            let (dx, dy) = sample_offset(index, samples);
            let ray = camera.ray((x as f64 + dx) / width * 2.0 - 1.0, 1.0 - (y as f64 + dy) / height * 2.0);
            if let Some(ray) = ray {
                let (c, d) = self.camera_ray(&ray, Sample { pixel, index }, meter, passed)?;
                for (sum, c) in color.iter_mut().zip(c) {
                    *sum += c;
                }
                if let Some(d) = d {
                    depth += f64::from(d);
                    covered += 1;
                }
            } else {
                meter.charge(1);
            }
            meter.rays.set(meter.rays.get() + 1);
            meter.check()?;
        }
        let depth = if covered > 0 { (depth / f64::from(covered)) as f32 } else { f32::INFINITY };
        Ok((color.map(|c| (c / f64::from(samples)) as f32), depth))
    }

    /// The premultiplied color along a camera ray and the depth of the opaque surface it ends at.
    fn camera_ray(&self, ray: &Ray, sample: Sample, meter: &Meter<'_>, passed: &mut Vec<Passed>) -> Result<([f64; 4], Option<f32>), RenderError> {
        let opaque = self.s.opaque_count / 3;
        let triangles = (self.s.indices.len() / 3) as u32;
        // The nearest opaque surface that is not discarded.
        let floor = self.closest_hit(ray, f64::from(ray.reach), 0..opaque, meter, &|hit| {
            self.in_view(hit) && self.covers(hit, ray) && surface(self.s, &self.fragment(hit)).is_some()
        });
        meter.check()?;
        // The transparent surfaces in front of it, nearest first.
        let (mut color, mut through) = ([0.0f64; 4], 1.0f64);
        let mut blend = |c: [f32; 4]| {
            for (sum, c) in color.iter_mut().zip(c) {
                *sum += through * f64::from(c);
            }
            through *= 1.0 - f64::from(c[3]);
            through > 0.0
        };
        let mut open = true;
        let reach = floor.map_or(f64::from(ray.reach), |hit| hit.t);
        passed.clear();
        while open && let Some(hit) = self.next_hit(ray, reach, opaque..triangles, meter, passed, floor.as_ref())? {
            pass(passed, &hit)?;
            if let Some(c) = self.shade(&self.surface(&hit, ray), sample, meter) {
                open = blend(c);
            }
        }
        let mut depth = None;
        if let Some(hit) = floor {
            let found = self.surface(&hit, ray);
            depth = Some(camera_depth(self.s, found.frag.pos));
            if open && let Some(c) = self.shade(&found, sample, meter) {
                blend(c);
            }
        }
        Ok((color, depth))
    }

    /// The next visible triangle of a range along a camera ray before `reach`, behind the surfaces
    /// it has passed. Drops earlier hits from `passed` once the ray moves to a greater distance.
    fn next_hit(
        &self,
        ray: &Ray,
        reach: f64,
        range: std::ops::Range<u32>,
        meter: &Meter<'_>,
        passed: &mut Vec<Passed>,
        floor: Option<&WideHit>,
    ) -> Result<Option<WideHit>, RenderError> {
        let last = passed.last().map_or(f64::NEG_INFINITY, |p| p.t);
        let accept = |hit: &WideHit| {
            let t = hit.t;
            // Triangles at the last distance are told apart by their numbers.
            if t == last {
                meter.charge(passed.len() as u64);
                if passed.iter().any(|p| p.t == t && p.tri == hit.tri) {
                    return false;
                }
            }
            t >= last
                && self.in_view(hit)
                && self.covers(hit, ray)
                && floor.is_none_or(|floor| off_floor(ray, self.corners(hit.tri), self.corners(floor.tri), floor))
        };
        let hit = self.closest_hit(ray, reach, range, meter, &accept);
        if let Some(hit) = hit {
            meter.charge(passed.len() as u64);
            passed.retain(|p| p.t == hit.t);
        }
        meter.check()?;
        Ok(hit)
    }

    /// The closest visible hit in the range before `reach` that `accept` takes.
    fn closest_hit(
        &self,
        ray: &Ray,
        reach: f64,
        range: std::ops::Range<u32>,
        meter: &Meter<'_>,
        accept: &dyn Fn(&WideHit) -> bool,
    ) -> Option<WideHit> {
        if range.is_empty() {
            return None;
        }
        meter.charge(1);
        let visible = |hit: &WideHit| range.contains(&hit.tri) && hit.t < reach && self.material(hit.tri).visible && accept(hit);
        self.bvh.closest_where(ray.origin, ray.dir, (reach as f32).next_up(), &visible, &|triangles| meter.open_box(triangles))
    }

    fn material(&self, tri: u32) -> &'a Material {
        let s = self.s;
        &s.materials[s.vertices[s.indices[tri as usize * 3] as usize].material as usize]
    }

    /// The corners of a triangle in ray space.
    fn corners(&self, tri: u32) -> [DVec3; 3] {
        [0, 1, 2].map(|k| {
            let p = Vec3::from(self.s.vertices[self.s.indices[tri as usize * 3 + k] as usize].pos);
            (p.as_dvec3() - self.shift.as_dvec3()).as_vec3().as_dvec3()
        })
    }

    /// The clip coordinates of a visible triangle's corners.
    fn clip(&self, tri: u32) -> [[f64; 4]; 3] {
        [0, 1, 2].map(|k| self.clip[self.s.indices[tri as usize * 3 + k] as usize].map(f64::from))
    }

    /// Whether a hit is in front of the camera and between the near and the far plane. The clip
    /// coordinates are the rasterizer's, so a surface on a plane counts for both or for neither.
    fn in_view(&self, hit: &WideHit) -> bool {
        let clip = self.clip(hit.tri);
        let at = |f: &dyn Fn(&[f64; 4]) -> f64| hit.w * f(&clip[0]) + hit.u * f(&clip[1]) + hit.v * f(&clip[2]);
        at(&|c| c[3]) > 0.0 && at(&|c| c[2]) >= 0.0 && at(&|c| c[3] - c[2]) >= 0.0
    }

    /// The clip x, y and w of a triangle's corners, and their determinant. It is above 0 when the
    /// triangle's winding on the screen is counterclockwise with y down, which is the rasterizer's
    /// front.
    fn screen(&self, tri: u32) -> ([DVec3; 3], f64) {
        let c = self.clip(tri).map(|c| DVec3::new(c[0], c[1], c[3]));
        (c, c[0].dot(c[1].cross(c[2])))
    }

    /// Whether a triangle holds a camera ray that hits it. A ray exactly on an edge belongs to the
    /// triangle for which the edge is a top or left edge, as a pixel center does in the rasterizer,
    /// so one of the two triangles at a shared edge holds it, and one of those around a corner.
    fn covers(&self, hit: &WideHit, ray: &Ray) -> bool {
        let weights = [hit.w, hit.u, hit.v];
        if weights.iter().all(|&w| w > NEAR_EDGE) {
            return true;
        }
        let (world, (screen, winding)) = (self.corners(hit.tri), self.screen(hit.tri));
        (0..3).all(|k| {
            let (i, j) = ((k + 1) % 3, (k + 2) % 3);
            if weights[k] > NEAR_EDGE || !on_line(ray, world[i], world[j]) {
                return true;
            }
            // The side of the edge that the ray is on once it moves right, and for a horizontal edge
            // once it moves down.
            let edge = screen[i].cross(screen[j]);
            let side = if edge.x != 0.0 { edge.x } else { -edge.y };
            side * winding > 0.0
        })
    }

    fn fragment(&self, hit: &WideHit) -> Frag {
        let (u, v) = (hit.u as f32, hit.v as f32);
        fragment(self.s, hit.tri as usize, [1.0 - u - v, u, v], self.screen(hit.tri).1 > 0.0)
    }

    fn surface(&self, hit: &WideHit, ray: &Ray) -> Surface {
        let frag = self.fragment(hit);
        let corners = self.corners(hit.tri);
        let face = (corners[1] - corners[0]).cross(corners[2] - corners[0]).normalize_or_zero();
        let face = if face.dot(ray.dir.as_dvec3()) > 0.0 { -face } else { face };
        let point = hit_point(corners, hit);
        Surface { frag, tri: hit.tri, face, origin: round_out(point, face) }
    }

    fn shade(&self, found: &Surface, sample: Sample, meter: &Meter<'_>) -> Option<[f32; 4]> {
        shade(self.s, &found.frag, &RayShadows { tracer: self, meter, sample, found })
    }

    /// Whether a shadow caster lies on a ray from a surface before `reach`.
    fn blocked(&self, from: &Surface, dir: DVec3, reach: f64, meter: &Meter<'_>) -> bool {
        meter.charge(1);
        let leaves = dir.dot(from.face) > 0.0;
        let traced_dir = dir.as_vec3();
        let d32 = traced_dir.as_dvec3();
        let reach = if reach.is_infinite() { reach } else { reach * dir.dot(d32) / d32.length_squared() };
        let accept = |hit: &WideHit| {
            // A ray that leaves the camera's side of a triangle cannot meet it again.
            if hit.t >= reach || (leaves && hit.tri == from.tri) {
                return false;
            }
            let s = self.s;
            let v = [0, 1, 2].map(|k| &s.vertices[s.indices[hit.tri as usize * 3 + k] as usize]);
            let m = v[0].material as usize;
            // In f64, where the sum of large coordinates stays finite.
            let w = [hit.w, hit.u, hit.v];
            let uv = |i: usize| (0..3).map(|k| w[k] * f64::from(v[k].uv[i])).sum::<f64>().clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32;
            self.casts[m] && blocks_light(s, &s.materials[m], || [uv(0), uv(1)])
        };
        self.bvh.occluded_where(from.origin, traced_dir, (reach as f32).next_up(), &accept, &|triangles| meter.open_box(triangles))
    }

    /// Two numbers in 0..1 for a pixel's sample. The samples of a pixel spread evenly over the unit
    /// square: steps of the powers of the plastic constant's inverse, from a start that depends on the
    /// pixel, the seed and `stream`, which numbers what the numbers are for.
    fn spread(&self, sample: Sample, stream: u64) -> (f64, f64) {
        let start = mix(mix(mix(u64::from(self.options.seed)) ^ sample.pixel) ^ stream);
        let at = |start: u32, step: u32| f64::from(start.wrapping_add(sample.index.wrapping_mul(step))) / 4_294_967_296.0;
        (at(start as u32, 0xC13F_A9A9), at((start >> 32) as u32, 0x91E1_0DA5))
    }

    /// A point on the unit disc.
    fn disc(&self, sample: Sample, stream: u64) -> (f64, f64) {
        let (a, b) = self.spread(sample, stream);
        let (sin, cos) = (b * TAU).sin_cos();
        (a.sqrt() * cos, a.sqrt() * sin)
    }

    /// A direction toward the disc of [`RayTraceOptions::light_angle`] around `axis`.
    fn toward_disc(&self, axis: DVec3, sample: Sample, stream: u64) -> DVec3 {
        let size = f64::from(self.options.light_angle).tan();
        if size == 0.0 {
            return axis.normalize_or_zero();
        }
        let (x, y) = self.disc(sample, stream);
        let axis = axis.normalize_or_zero();
        let (side, up) = axis.any_orthonormal_pair();
        (axis + (side * x + up * y) * size).normalize_or_zero()
    }
}

/// Whether a ray's line meets the line through `p` and `q`: `dir · ((p − o) × (q − o))` is 0, summed
/// exactly from its products of `f32` values.
fn on_line(ray: &Ray, p: DVec3, q: DVec3) -> bool {
    let (o, d) = (ray.origin.as_dvec3(), ray.dir.as_dvec3());
    let cross = |a: DVec3, b: DVec3, sign: f64| {
        let d = d * sign;
        [(d.x, a.y * b.z), (-d.x, a.z * b.y), (d.y, a.z * b.x), (-d.y, a.x * b.z), (d.z, a.x * b.y), (-d.z, a.y * b.x)]
    };
    let ([a, b, c, d, e, f], [g, h, i, j, k, l], [m, n, r, s, t, u]) = (cross(p, q, 1.0), cross(p, o, -1.0), cross(o, q, -1.0));
    sum_of_products([a, b, c, d, e, f, g, h, i, j, k, l, m, n, r, s, t, u]) == 0.0
}

/// The streams of [`Tracer::spread`]; light `i` has stream `LIGHTS + i`.
const AMBIENT: u64 = 0;
const ENVIRONMENT: u64 = 1;
const LIGHTS: u64 = 2;

/// A 64-bit mixing function (the finalizer of SplitMix64).
fn mix(x: u64) -> u64 {
    let x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Where in its pixel a sample's ray goes, 0 to 1 on both axes. A square count fills a grid in
/// rows, and any other count follows a Hammersley set.
fn sample_offset(sample: u32, samples: u32) -> (f64, f64) {
    let side = samples.isqrt();
    if side * side == samples {
        return ((f64::from(sample % side) + 0.5) / f64::from(side), (f64::from(sample / side) + 0.5) / f64::from(side));
    }
    ((f64::from(sample) + 0.5) / f64::from(samples), f64::from(sample.reverse_bits()) / 4_294_967_296.0)
}

/// Shadows found with rays from one surface.
struct RayShadows<'t, 'a> {
    tracer: &'t Tracer<'a>,
    meter: &'t Meter<'t>,
    sample: Sample,
    found: &'t Surface,
}

impl RayShadows<'_, '_> {
    fn blocked(&self, dir: DVec3, reach: f64) -> bool {
        self.tracer.blocked(self.found, dir, reach, self.meter)
    }
}

impl Shadows for RayShadows<'_, '_> {
    fn light(&self, index: usize, l: &Light, _: [f32; 3], _: [f32; 3], _: f32) -> f32 {
        if l.shadow < 0 {
            return 1.0;
        }
        let (t, stream) = (self.tracer, LIGHTS + index as u64);
        let blocked = if l.kind == 0 {
            self.blocked(t.toward_disc(-Vec3::from(l.dir).as_dvec3(), self.sample, stream), f64::INFINITY)
        } else {
            let mut to = Vec3::from(l.pos).as_dvec3() - t.shift.as_dvec3() - self.found.origin.as_dvec3();
            let radius = f64::from(t.options.light_radius);
            if radius > 0.0
                && let Some(axis) = to.try_normalize()
            {
                let ((x, y), (side, up)) = (t.disc(self.sample, stream), axis.any_orthonormal_pair());
                to += (side * x + up * y) * radius;
            }
            // A light at the surface itself is not blocked.
            to.try_normalize().is_some_and(|dir| self.blocked(dir, to.length()))
        };
        if blocked { 1.0 - l.shadow_darkness } else { 1.0 }
    }

    fn environment(&self, e: &EnvInfo, _: [f32; 3], _: [f32; 3], _: [f32; 3]) -> f32 {
        if e.shadow < 0 || e.sun == [0.0; 3] {
            return 1.0;
        }
        let dir = self.tracer.toward_disc(Vec3::from(e.sun).as_dvec3(), self.sample, ENVIRONMENT);
        if self.blocked(dir, f64::INFINITY) { 1.0 - e.shadow_darkness * e.key } else { 1.0 }
    }

    fn ambient(&self) -> f32 {
        let (s, reach) = (self.tracer.s, f64::from(self.tracer.options.ambient_distance));
        if reach == 0.0 || (s.env.is_none() && s.ambient == [0.0; 3]) {
            return 1.0;
        }
        // Directions around the face's normal, as dense as the cosine to it.
        let (x, y) = self.tracer.disc(self.sample, AMBIENT);
        let face = self.found.face;
        let (side, up) = face.any_orthonormal_pair();
        let dir = side * x + up * y + face * (1.0 - x * x - y * y).max(0.0).sqrt();
        if self.blocked(dir, reach) { 0.0 } else { 1.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bvh_triangle_limit_is_inclusive() {
        assert!(check_bvh_triangle_count(MAX_BVH_TRIANGLES).is_ok());
        assert!(matches!(
            check_bvh_triangle_count(MAX_BVH_TRIANGLES + 1),
            Err(RenderError::TooManyTriangles { count, limit }) if count > limit && limit == MAX_BVH_TRIANGLES as u64
        ));
    }

    #[test]
    fn a_hit_on_an_edge_that_a_plane_holds_is_on_that_plane() {
        // The ray meets the edge from vertex 1 to vertex 2, and the plane z = x holds that edge.
        let floor = [Vec3::new(0.1, 0.0, 0.0), Vec3::new(0.0, -0.1, 0.0), Vec3::new(0.0, 0.6, 0.0)];
        let plane = [DVec3::new(-1.0, -1.0, -1.0), DVec3::new(1.0, -1.0, 1.0), DVec3::new(0.0, 2.0, 0.0)];
        let (ray, floor, hit) = floor_hit(Vec3::new(0.0, 0.0, -3.7), floor);
        assert_ne!(1.0 - hit.u - hit.v, 0.0);
        assert_eq!(hit.w, 0.0);
        assert!(!off_floor(&ray, plane, floor, &hit));
    }

    #[test]
    fn far_corners_on_both_sides_of_a_plane_do_not_hide_a_step_from_it() {
        // The ray meets each floor at z = 1, with weights that are exact and weights that round.
        let level = |z: f64| [DVec3::new(-4.0, -4.0, z), DVec3::new(8.0, -4.0, z), DVec3::new(-4.0, 8.0, z)];
        let step = 1.0 / f64::from(1 << 20);
        for exponent in [10, 30, 50, 60] {
            let far = 2.0f32.powi(exponent);
            for top in [Vec3::new(0.0, 1.0, 2.0), Vec3::new(0.0, 2.0, 3.0)] {
                let (ray, floor, hit) = floor_hit(Vec3::ZERO, [Vec3::new(-far, -1.0, -far), Vec3::new(far, -1.0, far), top]);
                assert!((hit.t - 1.0).abs() < 1e-6, "{far} {top}: {}", hit.t);
                assert!(off_floor(&ray, level(1.0 - step), floor, &hit), "{far} {top}");
                assert!(!off_floor(&ray, level(1.0), floor, &hit), "{far} {top}");
            }
        }
    }

    /// A ray along z from `origin`, a triangle's corners and the ray's hit on it.
    fn floor_hit(origin: Vec3, floor: [Vec3; 3]) -> (Ray, [DVec3; 3], WideHit) {
        let ray = Ray { origin, dir: Vec3::Z, reach: 10.0 };
        let bvh = Bvh::try_from_triangles([(0, floor)]).unwrap();
        let hit = bvh.closest_where(ray.origin, ray.dir, ray.reach, &|_| true, &|_| true).unwrap();
        (ray, floor.map(|p| p.as_dvec3()), hit)
    }

    #[test]
    fn a_small_weight_of_a_far_corner_moves_a_hit_off_a_plane() {
        // The edge from vertex 1 to vertex 2 rises from depth 1 to about depth 2 at x = 1.
        let far = (1u64 << 60) as f32;
        let floor = [Vec3::new(0.0, 1.0, 1.0), Vec3::Z, Vec3::new(far, 0.0, far)];
        let plane = [DVec3::new(-4.0, -4.0, 1.0), DVec3::new(8.0, -4.0, 1.0), DVec3::new(-4.0, 8.0, 1.0)];
        let (ray, floor, hit) = floor_hit(Vec3::X, floor);
        assert_eq!((hit.t, hit.u), (2.0, 1.0));
        assert!(off_floor(&ray, plane, floor, &hit));
    }

    #[test]
    fn a_long_search_stops_once_another_thread_cancels_or_spends_the_limit() {
        let shared = |limit: u64, stopped: bool| Shared {
            spent: AtomicU64::new(0),
            limit,
            done: AtomicU64::new(0),
            total: 1,
            stopped: AtomicBool::new(stopped),
            progress: &|_, _| true,
        };
        // How many boxes one search opens, at most `most`.
        let opened = |meter: &Meter<'_>, most: u64| (0..most).take_while(|_| meter.open_box(1)).count() as u64;
        let canceled = shared(u64::MAX, true);
        let meter = Meter::new(&canceled);
        assert!(opened(&meter, 4 * STEP) < 4 * STEP);
        assert_eq!(meter.check(), Err(RenderError::Canceled));
        let spent = shared(8 * STEP, false);
        let meter = Meter::new(&spent);
        spent.spent.store(8 * STEP, Ordering::Relaxed);
        assert!(opened(&meter, 4 * STEP) < 2 * STEP);
        assert!(matches!(meter.check(), Err(RenderError::TooMuchWork { .. })));
        let free = shared(u64::MAX, false);
        assert_eq!(opened(&Meter::new(&free), 4 * STEP), 4 * STEP);
    }
}
