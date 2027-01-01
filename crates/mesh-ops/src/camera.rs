//! Orbit camera (texture painting navigation) and picking rays.

use glam::{DVec4, Mat4, Quat, Vec2, Vec3, Vec4};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OrbitCamera {
    pub target: Vec3,
    /// Radians around Y.
    pub yaw: f32,
    /// Radians above the horizon, clamped to ±89°.
    pub pitch: f32,
    pub distance: f32,
    /// Vertical field of view, degrees.
    pub fov: f32,
    /// Scene radius (sets the clip planes).
    pub scene_radius: f32,
    /// Orthographic projection instead of perspective.
    #[serde(default)]
    pub ortho: bool,
    /// Free (trackball) rotation: the camera turns about its own axes, and can roll and turn
    /// over. Constrained rotation (the default) keeps the horizon level.
    #[serde(default)]
    pub free: bool,
    /// The camera's orientation while `free`. With the normalized orientation `q`, the eye is at
    /// `target + (q * Z) * distance`, and `q * Y` points up the screen. When the stored orientation
    /// is missing, zero or non-finite, the camera uses `yaw` and `pitch` to get `q`.
    #[serde(default = "missing_orientation")]
    pub orient: Quat,
}

fn missing_orientation() -> Quat {
    Quat::from_xyzw(0.0, 0.0, 0.0, 0.0)
}

/// The largest pitch, in degrees above or below the horizon.
const MAX_PITCH: f32 = 89.0;

impl Default for OrbitCamera {
    fn default() -> Self {
        let (yaw, pitch) = (0.0, 0.12);
        OrbitCamera {
            target: Vec3::ZERO,
            yaw,
            pitch,
            distance: 5.0,
            fov: 40.0,
            scene_radius: 1.0,
            ortho: false,
            free: false,
            orient: Self::orientation_from_angles(yaw, pitch),
        }
    }
}

/// A ray in world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    pub origin: Vec3,
    pub dir: Vec3,
}

impl OrbitCamera {
    /// The world-space eye, offset from the target by `distance` in the direction set by
    /// `yaw` and `pitch` while constrained or by the effective orientation's +Z while free.
    pub fn eye(&self) -> Vec3 {
        if self.free {
            return self.target + self.free_orientation() * Vec3::Z * self.distance;
        }
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        self.target + Vec3::new(cp * sy, sp, cp * cy) * self.distance
    }

    pub fn forward(&self) -> Vec3 {
        (self.target - self.eye()).try_normalize().unwrap_or(Vec3::NEG_Z)
    }

    /// The direction [`OrbitCamera::view`] turns up the screen: the world's Y axis while
    /// constrained, the camera's own while free.
    pub fn up(&self) -> Vec3 {
        if self.free { self.free_orientation() * Vec3::Y } else { Vec3::Y }
    }

    /// The orientation of a level camera at `yaw` and `pitch` (radians).
    pub fn orientation_from_angles(yaw: f32, pitch: f32) -> Quat {
        Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-pitch)
    }

    /// `orient` with unit length, or the orientation of `yaw` and `pitch` when it has no
    /// direction.
    fn free_orientation(&self) -> Quat {
        let orientation = Vec4::from(self.orient);
        let scale = orientation.abs().max_element();
        if !orientation.is_finite() || scale == 0.0 {
            return Self::orientation_from_angles(self.yaw, self.pitch);
        }
        let scaled = Vec4::from_array(orientation.to_array().map(|component| component / scale));
        Quat::from_vec4(scaled.normalize())
    }

    /// Turn the camera to `yaw` and `pitch` (radians), level: a free camera loses its roll. The
    /// pitch is clamped to ±89°. Angles that produce no finite view leave the camera unchanged.
    pub fn set_angles(&mut self, yaw: f32, pitch: f32) {
        if !(yaw.is_finite() && pitch.is_finite()) {
            return;
        }
        let pitch = clamp_pitch(pitch);
        self.replace_if_finite(OrbitCamera { yaw, pitch, orient: Self::orientation_from_angles(yaw, pitch), ..*self });
    }

    /// Switch between free and constrained rotation. The direction of view stays, up to the ±89°
    /// limit of constrained rotation, which also drops the roll. A switch that produces no finite
    /// view leaves the camera unchanged.
    pub fn set_free(&mut self, free: bool) {
        if free == self.free {
            return;
        }
        let mut switched = OrbitCamera { free, ..*self };
        if free {
            switched.orient = Self::orientation_from_angles(self.yaw, self.pitch);
        } else {
            switched.angles_from_orientation();
        }
        self.replace_if_finite(switched);
    }

    /// Set `yaw` and `pitch` from the free orientation. Looking straight up or down keeps the yaw.
    fn angles_from_orientation(&mut self) {
        let back = self.free_orientation() * Vec3::Z;
        self.pitch = clamp_pitch(back.y.clamp(-1.0, 1.0).asin());
        if back.x.hypot(back.z) > 1e-6 {
            self.yaw = back.x.atan2(back.z);
        }
    }

    /// Become `candidate`, unless its eye rounds to its target or its view is not finite.
    fn replace_if_finite(&mut self, candidate: OrbitCamera) {
        if candidate.has_view_axes() && candidate.view_proj(1.0).is_finite() {
            *self = candidate;
        }
    }

    /// Whether the direction from the eye to the target and the direction to the right of it can
    /// be normalized. [`OrbitCamera::view`] normalizes both, which panics for a vector without a
    /// direction when an app turns on glam's assertions.
    fn has_view_axes(&self) -> bool {
        let forward = (self.target - self.eye()).try_normalize().filter(|forward| forward.is_normalized());
        forward.is_some_and(|forward| forward.cross(self.up()).try_normalize().is_some())
    }

    /// The world-to-view matrix looking from the eye at the target. The up direction is world +Y
    /// while constrained or the effective orientation's +Y while free.
    pub fn view(&self) -> Mat4 {
        Mat4::look_at_rh(self.eye(), self.target, self.up())
    }

    /// The vertical field of view in radians, with `fov` clamped to 5° to 150°. Perspective and
    /// orthographic projection, [`OrbitCamera::pan`] and [`OrbitCamera::frame`] all use it.
    fn fov_radians(&self) -> f32 {
        self.fov.clamp(5.0, 150.0).to_radians()
    }

    pub fn proj(&self, aspect: f32) -> Mat4 {
        let r = self.scene_radius.max(1e-3);
        let near = (self.distance - r * 4.0).max(r * 0.01).max(1e-4);
        let far = self.distance + r * 50.0;
        let aspect = if aspect.is_finite() && aspect > 1e-4 { aspect } else { 1.0 };
        if self.ortho {
            let h = self.distance * (self.fov_radians() * 0.5).tan();
            Mat4::orthographic_rh(-h * aspect, h * aspect, -h, h, near.min(0.01), far)
        } else {
            Mat4::perspective_rh(self.fov_radians(), aspect, near, far)
        }
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        self.proj(aspect) * self.view()
    }

    /// Frame a bounding box, keeping the current angles. A box whose center or framing distance
    /// is not finite, or whose framed view-projection at aspect 1 is not finite (an eye that
    /// rounds to the target, or terms past the `f32` range), leaves the camera unchanged.
    pub fn frame(&mut self, lo: Vec3, hi: Vec3) {
        let _ = self.frame_with_aspect(lo, hi, 1.0);
    }

    /// Frames a bounding box at the viewport's width-to-height `aspect`, keeping the angles.
    /// Returns an error and leaves the camera unchanged when `aspect` is not finite or is at
    /// most 0.0001, or when no finite, invertible view-projection contains every box corner.
    pub fn frame_with_aspect(&mut self, lo: Vec3, hi: Vec3, aspect: f32) -> crate::Result<()> {
        if !aspect.is_finite() || aspect <= 1e-4 {
            return Err(crate::GeomError::Invalid("camera aspect must be finite and greater than 0.0001".into()));
        }
        let target = ((lo.as_dvec3() + hi.as_dvec3()) * 0.5).as_vec3();
        let reach = (lo.as_dvec3() - target.as_dvec3()).abs().max((hi.as_dvec3() - target.as_dvec3()).abs());
        let r = (reach.length() as f32).max(1e-3);
        let vertical = self.fov_radians() * 0.5;
        let angle = if aspect < 1.0 { (vertical.tan() * aspect).atan() } else { vertical };
        let distance = r / angle.sin() * 1.1;
        if !(target.is_finite() && distance.is_finite()) {
            return Err(crate::GeomError::Invalid("camera framing bounds do not produce a finite view".into()));
        }
        // Rounding in the combined view-projection can push a corner just past the clip edge, so
        // the distance grows a few times before the box is rejected.
        let framed = OrbitCamera { target, scene_radius: r, distance, ..*self };
        for factor in (0..8).map(|i| 1.25f32.powi(i)) {
            let candidate = OrbitCamera { distance: distance * factor, ..framed };
            if candidate.distance.is_finite() && candidate.frames_box(lo, hi, aspect) {
                *self = candidate;
                return Ok(());
            }
        }
        Err(crate::GeomError::Invalid("camera framing bounds do not produce a finite view".into()))
    }

    /// Whether the view-projection at `aspect` is finite and invertible in `f64` (as
    /// [`OrbitCamera::ray`] inverts it) and maps every box corner in front of the eye inside the
    /// clip volume (x and y in -1..1, depth in 0..1), both through [`OrbitCamera::view_proj`], the
    /// matrix a renderer uses, and through [`OrbitCamera::project`].
    fn frames_box(&self, lo: Vec3, hi: Vec3, aspect: f32) -> bool {
        if !self.has_view_axes() {
            return false;
        }
        let view_proj = self.view_proj(aspect);
        if !view_proj.is_finite() {
            return false;
        }
        let combined = self.proj(aspect).as_dmat4() * self.view().as_dmat4();
        let determinant = combined.determinant();
        if !(determinant.is_finite() && determinant != 0.0 && combined.inverse().is_finite()) {
            return false;
        }
        for ndc in [Vec2::new(-1.0, -1.0), Vec2::new(-1.0, 1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::ZERO] {
            let ray = self.ray(ndc, aspect);
            if !(ray.origin.is_finite() && ray.dir.is_finite()) {
                return false;
            }
        }
        let view = self.view();
        [lo.x, hi.x].into_iter().all(|x| {
            [lo.y, hi.y].into_iter().all(|y| {
                [lo.z, hi.z].into_iter().all(|z| {
                    let p = Vec3::new(x, y, z).extend(1.0);
                    if -(view * p).z <= 1e-6 {
                        return false;
                    }
                    let c = view_proj * p;
                    if !(c.is_finite() && c.w > 1e-6) {
                        return false;
                    }
                    let ndc = c.truncate() / c.w;
                    let inside = |q: Vec3| q.is_finite() && q.x.abs() <= 1.0 && q.y.abs() <= 1.0 && (0.0..=1.0).contains(&q.z);
                    inside(ndc) && self.project(p.truncate(), aspect).is_some_and(inside)
                })
            })
        })
    }

    /// Turn the camera around the target by `dx` and `dy` radians: a constrained camera changes its
    /// yaw, and its pitch up to ±89°, and a free one turns about its own axes. A movement
    /// that produces no finite view leaves the camera unchanged.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        if !(dx.is_finite() && dy.is_finite()) {
            return;
        }
        let candidate = if self.free {
            let orient = (self.free_orientation() * Quat::from_rotation_y(-dx) * Quat::from_rotation_x(-dy)).normalize();
            let mut turned = OrbitCamera { orient, ..*self };
            turned.angles_from_orientation();
            turned
        } else {
            let pitch = self.pitch + dy;
            if !pitch.is_finite() {
                return;
            }
            OrbitCamera { yaw: self.yaw - dx, pitch: clamp_pitch(pitch), ..*self }
        };
        self.replace_if_finite(candidate);
    }

    /// Pan by a screen fraction (dx, dy in viewport heights). A movement that collapses the eye
    /// onto the target or produces a non-finite view leaves the camera unchanged.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        let f = self.forward();
        let right = f.cross(self.up()).try_normalize().unwrap_or(Vec3::X);
        let up = right.cross(f);
        let scale = self.distance * (self.fov_radians() * 0.5).tan() * 2.0;
        self.replace_if_finite(OrbitCamera { target: self.target + (-right * dx + up * dy) * scale, ..*self });
    }

    /// Dolly by a factor exponent (positive zooms in). The camera stays unchanged if the amount
    /// or the resulting view-projection at aspect 1 is non-finite, or if the eye rounds to the target.
    pub fn zoom(&mut self, amount: f32) {
        if !amount.is_finite() {
            return;
        }
        let r = self.scene_radius.max(1e-3);
        let scaled = self.distance * (-amount).exp();
        let distance = if self.distance > r * 200.0 { scaled.max(r * 0.05) } else { scaled.clamp(r * 0.05, r * 200.0) };
        self.replace_if_finite(OrbitCamera { distance, ..*self });
    }

    /// Ray through a viewport point given in normalized device coordinates (-1..1, y up). It
    /// starts on the near plane: [`OrbitCamera::proj`] has a depth range of 0 to 1. The
    /// view-projection is inverted and the points unprojected in `f64`, where the determinant of
    /// a large scene's matrix and the squared length of the ray do not leave the range.
    pub fn ray(&self, ndc: Vec2, aspect: f32) -> Ray {
        let inv = (self.proj(aspect).as_dmat4() * self.view().as_dmat4()).inverse();
        let (x, y) = (f64::from(ndc.x), f64::from(ndc.y));
        let a = inv * DVec4::new(x, y, 0.0, 1.0);
        let b = inv * DVec4::new(x, y, 1.0, 1.0);
        let (a, b) = (a.truncate() / a.w, b.truncate() / b.w);
        let origin = a.as_vec3();
        let dir = (b - a).try_normalize().map(|d| d.as_vec3()).filter(|d| d.is_finite()).unwrap_or(self.forward());
        Ray { origin, dir }
    }

    /// Project a world point to finite NDC (x, y in -1..1 within the viewport, y up; z depth).
    /// In both projection modes the point's depth in front of the eye must be over 1e-6.
    pub fn project(&self, p: Vec3, aspect: f32) -> Option<Vec3> {
        let in_view = self.view() * p.extend(1.0);
        // The view looks down -Z.
        if -in_view.z <= 1e-6 {
            return None;
        }
        perspective_divide(self.proj(aspect) * in_view)
    }

    /// Project a world point to NDC with a view-projection matrix that
    /// [`OrbitCamera::view_proj`] returned, for callers that project many points through one
    /// camera and viewport. Returns `None` for non-finite NDC or a point behind a perspective
    /// camera. With an orthographic matrix, points behind the camera still project here.
    #[inline]
    pub fn project_with_view_projection(view_projection: Mat4, p: Vec3) -> Option<Vec3> {
        perspective_divide(view_projection * p.extend(1.0))
    }
}

/// `pitch` (radians) within ±[`MAX_PITCH`].
fn clamp_pitch(pitch: f32) -> f32 {
    pitch.clamp(-MAX_PITCH.to_radians(), MAX_PITCH.to_radians())
}

/// The finite NDC of a clip-space point with a homogeneous coordinate above 1e-6.
fn perspective_divide(clip: Vec4) -> Option<Vec3> {
    (clip.w > 1e-6).then(|| clip.truncate() / clip.w).filter(|ndc| ndc.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_encloses_a_translated_box_around_the_stored_target() {
        let mut camera = OrbitCamera { yaw: 0.0, pitch: 0.0, ..OrbitCamera::default() };
        let (lo, hi) = (1e8f32, 1e8f32 + 8.0);
        camera.frame_with_aspect(Vec3::splat(lo), Vec3::splat(hi), 1.0).unwrap();
        for x in [lo, hi] {
            for y in [lo, hi] {
                for z in [lo, hi] {
                    let projected = camera.project(Vec3::new(x, y, z), 1.0).unwrap();
                    assert!(projected.x.abs() <= 1.0 && projected.y.abs() <= 1.0, "{projected:?}");
                }
            }
        }
    }

    #[test]
    fn framing_rejects_a_singular_view_projection() {
        let camera = OrbitCamera { ortho: true, pitch: 0.0, ..OrbitCamera::default() };
        for aspect in [1e38, f32::MAX] {
            let mut framed = camera;
            if framed.frame_with_aspect(-Vec3::ONE, Vec3::ONE, aspect).is_ok() {
                let ray = framed.ray(Vec2::ZERO, aspect);
                assert!(ray.origin.is_finite() && ray.dir.is_finite(), "{aspect}: {ray:?}");
            } else {
                assert_eq!(framed, camera);
            }
        }
    }

    #[test]
    fn orthographic_framing_requires_finite_viewport_rays() {
        let camera = OrbitCamera { ortho: true, yaw: 0.0, pitch: 0.0, ..OrbitCamera::default() };
        let mut framed = camera;
        let aspect = 1.2e38;
        if framed.frame_with_aspect(Vec3::new(2.2e38, 0.0, -1.0), Vec3::new(2.2e38, 0.0, 1.0), aspect).is_ok() {
            for ndc in [Vec2::new(-1.0, -1.0), Vec2::new(-1.0, 1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::ZERO, Vec2::new(0.9, 0.0)] {
                let ray = framed.ray(ndc, aspect);
                assert!(ray.origin.is_finite() && ray.dir.is_finite(), "{ndc:?}: {ray:?}");
            }
        } else {
            assert_eq!(framed, camera);
        }
    }

    #[test]
    fn framing_keeps_corners_inside_the_combined_view_projection() {
        let camera = OrbitCamera { yaw: 0.0, pitch: 0.0, ..OrbitCamera::default() };
        let (lo, hi) = (Vec3::new(1e8, -1.0, -1.0), Vec3::new(1e8 + 16.0, 1.0, 1.0));
        let mut framed = camera;
        framed.frame_with_aspect(lo, hi, 1.0).unwrap();
        let view_proj = framed.view_proj(1.0);
        for x in [lo.x, hi.x] {
            for y in [lo.y, hi.y] {
                for z in [lo.z, hi.z] {
                    let c = view_proj * Vec3::new(x, y, z).extend(1.0);
                    let ndc = c.truncate() / c.w;
                    assert!(ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0 && (0.0..=1.0).contains(&ndc.z), "{ndc:?}");
                }
            }
        }
    }

    #[test]
    fn framing_keeps_corners_inside_the_depth_range() {
        let camera = OrbitCamera { yaw: 0.0, pitch: 0.0, ..OrbitCamera::default() };
        let (lo, hi) = (Vec3::new(1e8, -1.0, 1_000_000_064.0), Vec3::new(1e8 + 8.0, 1.0, 1_000_000_064.0));
        let mut framed = camera;
        if framed.frame_with_aspect(lo, hi, 0.3).is_ok() {
            let view_proj = framed.view_proj(0.3);
            for x in [lo.x, hi.x] {
                for y in [lo.y, hi.y] {
                    let c = view_proj * Vec3::new(x, y, lo.z).extend(1.0);
                    let ndc = c.truncate() / c.w;
                    assert!((0.0..=1.0).contains(&ndc.z), "{ndc:?}");
                }
            }
        } else {
            assert_eq!(framed, camera);
        }
    }

    #[test]
    fn pan_preserves_the_camera_when_rounding_would_collapse_the_eye() {
        let mut camera = OrbitCamera {
            target: Vec3::new(67_108_860.0, 0.0, -67_108_864.0),
            yaw: std::f32::consts::FRAC_PI_4,
            pitch: 0.0,
            distance: 5.0,
            fov: 150.0,
            ..OrbitCamera::default()
        };
        assert!(camera.view().is_finite());
        let before = camera;
        camera.pan(-0.25, 0.0);
        assert_eq!(camera, before);
        assert!(camera.view().is_finite());
    }

    #[test]
    fn framing_keeps_box_corners_inside_a_portrait_viewport() {
        for ortho in [false, true] {
            for aspect in [0.25, 1.0, 4.0] {
                let mut camera = OrbitCamera { yaw: 0.0, pitch: 0.0, ortho, ..OrbitCamera::default() };
                camera.frame_with_aspect(-Vec3::ONE, Vec3::ONE, aspect).unwrap();
                for x in [-1.0, 1.0] {
                    for y in [-1.0, 1.0] {
                        for z in [-1.0, 1.0] {
                            let point = camera.project(Vec3::new(x, y, z), aspect).unwrap();
                            assert!(point.x.abs() <= 1.0 && point.y.abs() <= 1.0, "{ortho} {aspect}: {point:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn portrait_framing_keeps_zoom_continuous_beyond_the_default_distance_limit() {
        for ortho in [false, true] {
            let mut camera = OrbitCamera { ortho, ..OrbitCamera::default() };
            camera.frame_with_aspect(-Vec3::ONE, Vec3::ONE, 0.001).unwrap();
            let distance = camera.distance;
            for amount in [0.0, -0.1, 0.1, f32::NAN] {
                let mut zoomed = camera;
                zoomed.zoom(amount);
                if amount == 0.0 || amount.is_nan() {
                    assert_eq!(zoomed.distance, distance);
                } else if amount < 0.0 {
                    assert!(zoomed.distance > distance);
                } else {
                    assert!(zoomed.distance < distance && zoomed.distance > distance * 0.8);
                }
            }
        }
    }

    #[test]
    fn framing_rejects_invalid_aspects_without_changing_the_camera() {
        let camera = OrbitCamera::default();
        for aspect in [0.0, -1.0, 1e-4, f32::NAN, f32::INFINITY] {
            let mut framed = camera;
            assert!(framed.frame_with_aspect(-Vec3::ONE, Vec3::ONE, aspect).is_err());
            assert_eq!(framed, camera);
        }
    }

    #[test]
    fn orbit_preserves_the_camera_when_the_eye_would_round_to_its_target() {
        let camera = OrbitCamera { target: Vec3::splat(1e8), distance: 5.0, pitch: 0.0, ..OrbitCamera::default() };
        assert!(camera.view().is_finite());
        for (dx, dy) in [(-std::f32::consts::FRAC_PI_4, 0.0), (f32::NAN, 0.0), (0.0, f32::NAN)] {
            let mut moved = camera;
            moved.orbit(dx, dy);
            assert_eq!(moved, camera);
            assert!(moved.view_proj(1.0).is_finite());
        }
    }

    #[test]
    fn constrained_orbit_ignores_a_pitch_sum_that_overflows() {
        let camera = OrbitCamera { pitch: f32::MAX, ..OrbitCamera::default() };
        let mut moved = camera;
        moved.orbit(0.25, f32::MAX);
        assert_eq!(moved, camera);
    }

    #[test]
    fn zoom_ignores_non_finite_deltas() {
        let camera = OrbitCamera::default();
        for amount in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut zoomed = camera;
            zoomed.zoom(amount);
            assert_eq!(zoomed, camera);
        }
    }

    #[test]
    fn translated_camera_rays_keep_a_finite_origin() {
        let camera = OrbitCamera { target: Vec3::new(0.0, 0.0, 16_777_212.0), distance: 4.0, pitch: 0.0, ..OrbitCamera::default() };
        for aspect in [0.5, 1.0, 2.0] {
            for point in [Vec2::ZERO, Vec2::new(0.5, -0.25)] {
                let ray = camera.ray(point, aspect);
                assert!(ray.origin.is_finite() && ray.dir.is_finite(), "{ray:?}");
                assert!((ray.dir.length() - 1.0).abs() < 0.00001, "{ray:?}");
            }
        }
    }

    #[test]
    fn center_ray_points_at_target_and_projection_inverts() {
        let mut c = OrbitCamera::default();
        c.frame(Vec3::splat(-1.0), Vec3::splat(1.0));
        let r = c.ray(Vec2::ZERO, 1.5);
        assert!((r.dir - c.forward()).length() < 1e-4);
        let p = Vec3::new(0.3, -0.2, 0.1);
        let ndc = c.project(p, 1.5).unwrap();
        let r = c.ray(ndc.truncate(), 1.5);
        let to_p = (p - r.origin).normalize();
        assert!(to_p.dot(r.dir) > 0.9999);
    }

    #[test]
    fn pitch_is_clamped_and_zoom_bounded() {
        let mut c = OrbitCamera::default();
        c.orbit(0.0, 10.0);
        assert!(c.pitch <= 89f32.to_radians() + 1e-6);
        for _ in 0..1000 {
            c.zoom(1.0);
        }
        assert!(c.distance > 0.0 && c.distance.is_finite());
        let _ = c.proj(f32::NAN);
    }

    #[test]
    fn constrained_orbit_keeps_the_horizon_and_free_orbit_turns_over() {
        let mut c = OrbitCamera::default();
        c.orbit(0.0, 10.0);
        assert!(c.up() == Vec3::Y && c.pitch <= 89f32.to_radians() + 1e-6, "constrained stops at the pole");

        let mut c = OrbitCamera::default();
        c.set_free(true);
        let before = c.eye();

        // Half a turn over the top puts the camera upside down.
        c.orbit(0.0, std::f32::consts::PI);
        assert!(c.up().y < -0.99, "the camera is upside down: {}", c.up());
        assert!((c.eye() - before).length() > 1.0, "the eye went round");
        assert!((c.view() * c.target.extend(1.0)).z < 0.0, "the target stays in front of the camera");
    }

    #[test]
    fn switching_rotation_mode_keeps_the_direction_of_view() {
        let mut c = OrbitCamera { yaw: 0.7, pitch: 0.3, ..OrbitCamera::default() };
        let eye = c.eye();
        c.set_free(true);
        assert!((c.eye() - eye).length() < 1e-4, "free keeps the view");
        c.orbit(0.2, -0.1);
        let (turned, up) = (c.eye(), c.up());
        assert!((turned - eye).length() > 0.1);
        c.set_free(true);
        assert_eq!(c.up(), up, "a free camera that is set free keeps its roll");
        c.set_free(false);
        assert!((c.eye() - turned).length() < 1e-4, "constrained keeps the view");
        assert_eq!(c.up(), Vec3::Y);

        // Far from the origin, the eye straight above the target rounds onto it at 89°.
        let up = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let mut far = OrbitCamera { target: Vec3::splat(1e8), distance: 4.0001, free: true, orient: up, ..OrbitCamera::default() };
        assert!(far.eye() != far.target);
        let before = far;
        far.set_free(false);
        assert_eq!(far, before);

        // An orientation written to the field is followed as well.
        let mut c = OrbitCamera { free: true, orient: OrbitCamera::orientation_from_angles(1.0, -0.5), ..OrbitCamera::default() };
        c.set_free(false);
        assert!((c.yaw - 1.0).abs() < 1e-5 && (c.pitch + 0.5).abs() < 1e-5, "yaw {}, pitch {}", c.yaw, c.pitch);
    }

    #[test]
    fn leaving_free_rotation_near_the_pole_keeps_the_azimuth() {
        let orient = OrbitCamera::orientation_from_angles(std::f32::consts::PI, 89.999_f32.to_radians());
        let mut c = OrbitCamera { yaw: 0.0, free: true, orient, ..OrbitCamera::default() };
        let before = c.eye() - c.target;
        c.set_free(false);
        assert!(!c.free);
        assert_eq!(c.pitch, MAX_PITCH.to_radians());
        assert!(before.z < 0.0 && (c.eye() - c.target).z < 0.0);
    }

    #[test]
    fn set_angles_levels_a_free_camera_and_stays_inside_the_pitch_limit() {
        let mut c = OrbitCamera::default();
        c.set_free(true);
        c.orbit(0.4, 2.5);
        c.set_angles(0.6, 0.25);
        let level = OrbitCamera { yaw: 0.6, pitch: 0.25, ..OrbitCamera::default() };
        assert!((c.eye() - level.eye()).length() < 1e-4, "{} {}", c.eye(), level.eye());
        assert!(c.up().y > 0.0 && c.forward().cross(c.up()).y.abs() < 1e-5, "the horizon is level");

        for free in [false, true] {
            let mut c = OrbitCamera { free, ..OrbitCamera::default() };
            c.set_angles(0.0, 3.0);
            assert_eq!(c.pitch, 89f32.to_radians());
            c.set_angles(0.0, 0.25);
            let before = c;
            c.set_angles(f32::NAN, 0.0);
            assert_eq!(c, before);
            for pitch in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                c.set_angles(0.0, pitch);
                assert_eq!(c, before, "free {free}, pitch {pitch}");
                c.orbit(0.0, pitch);
                assert_eq!(c, before, "free {free}, pitch delta {pitch}");
            }
        }
    }

    #[test]
    fn zoom_leaves_the_camera_unchanged_when_the_view_direction_overflows() {
        for free in [false, true] {
            let mut camera = OrbitCamera::default();
            camera.set_free(free);
            camera.frame(Vec3::splat(-1e18), Vec3::splat(1e18));
            let framed = camera;
            assert!(framed.distance > 1e18, "{}", framed.distance);
            // The eye is finite there, but the square of its distance to the target is not.
            camera.zoom(-2.0);
            assert_eq!(camera, framed);
        }
    }

    #[test]
    fn a_free_camera_pans_along_its_own_axes_and_ignores_turns_that_are_not_finite() {
        // Rolled by a quarter turn, the screen's up direction is the world's -X axis.
        let mut c = OrbitCamera { free: true, orient: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), ..OrbitCamera::default() };
        assert!((c.up() - Vec3::NEG_X).length() < 1e-5, "{}", c.up());
        let before = c;
        for (dx, dy) in [(f32::NAN, 0.0), (0.0, f32::INFINITY)] {
            c.orbit(dx, dy);
            assert_eq!(c, before);
        }
        c.pan(0.0, 0.5);
        let moved = c.target - before.target;
        assert!(moved.x < -0.5 && moved.y.abs() < 1e-4 && moved.z.abs() < 1e-4, "{moved}");
    }

    #[test]
    fn free_camera_keeps_its_rotation_at_extreme_quaternion_scales() {
        let camera = OrbitCamera { free: true, orient: Quat::from_xyzw(0.0, 0.5, 0.5, 0.0), ..OrbitCamera::default() };
        for component in [f32::MAX, 1e-22, f32::from_bits(1)] {
            let scaled = OrbitCamera { orient: Quat::from_xyzw(0.0, component, component, 0.0), ..camera };
            assert!(scaled.eye().abs_diff_eq(camera.eye(), 1e-5), "{component}");
            assert!(scaled.up().abs_diff_eq(camera.up(), 1e-5), "{component}");
        }
    }

    #[test]
    fn an_orientation_without_a_direction_counts_as_the_angles() {
        let level = OrbitCamera { yaw: 0.7, pitch: 0.3, ..OrbitCamera::default() };
        for orient in [Quat::from_xyzw(0.0, 0.0, 0.0, 0.0), Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0)] {
            let c = OrbitCamera { free: true, orient, ..level };
            assert!((c.eye() - level.eye()).length() < 1e-4, "{orient}: {}", c.eye());
            assert!(c.view_proj(1.0).is_finite());
        }
        // The length of an orientation does not move the eye.
        let long = OrbitCamera { free: true, orient: level.orient * 3.0, ..level };
        assert!(((long.eye() - long.target).length() - long.distance).abs() < 1e-4);
    }

    #[test]
    fn a_camera_stored_without_free_rotation_is_constrained() {
        let stored = r#"{"target":[1.0,2.0,3.0],"yaw":0.5,"pitch":0.25,"distance":4.0,"fov":40.0,"scene_radius":2.0}"#;
        let c: OrbitCamera = serde_json::from_str(stored).unwrap();
        assert!(!c.free && !c.ortho);
        let mut turned = c;
        turned.set_free(true);
        assert!((turned.eye() - c.eye()).length() < 1e-4);
        turned.orbit(0.3, 2.0);
        let read: OrbitCamera = serde_json::from_str(&serde_json::to_string(&turned).unwrap()).unwrap();
        assert_eq!(read, turned);
    }

    #[test]
    fn a_free_camera_stored_without_an_orientation_uses_its_angles() {
        let stored = r#"{"target":[1.0,2.0,3.0],"yaw":0.5,"pitch":0.25,"distance":4.0,"fov":40.0,"scene_radius":2.0,"free":true}"#;
        let c: OrbitCamera = serde_json::from_str(stored).unwrap();
        let level = OrbitCamera { free: false, ..c };
        assert!(c.free);
        assert!(c.eye().abs_diff_eq(level.eye(), 1e-5));
    }

    #[test]
    fn a_shared_view_projection_projects_like_the_camera() {
        let c = OrbitCamera { yaw: 0.4, ..OrbitCamera::default() };
        let view_proj = c.view_proj(1.5);
        let p = Vec3::new(0.3, -0.2, 0.1);
        let (one, shared) = (c.project(p, 1.5).unwrap(), OrbitCamera::project_with_view_projection(view_proj, p).unwrap());
        assert!((one - shared).length() < 1e-5, "{one} {shared}");
        assert_eq!(OrbitCamera::project_with_view_projection(view_proj, c.eye() - c.forward()), None);
    }

    #[test]
    fn orthographic_projection_finds_nothing_behind_the_camera() {
        for ortho in [false, true] {
            let c = OrbitCamera { ortho, ..OrbitCamera::default() };
            let behind = c.eye() - c.forward();
            assert!(c.project(behind, 1.5).is_none(), "ortho {ortho}");
            assert_eq!(OrbitCamera::project_with_view_projection(c.view_proj(1.5), behind).is_some(), ortho);
            assert!(c.project(c.eye() - c.forward() * 1e-3, 1.5).is_none(), "ortho {ortho}");
            assert!(c.project(c.target, 1.5).is_some(), "ortho {ortho}");
        }
    }

    #[test]
    fn projection_rejects_overflow_in_the_perspective_divide() {
        let c = OrbitCamera { yaw: 0.0, pitch: 0.0, distance: 1.0, ..OrbitCamera::default() };
        let p = Vec3::new(f32::MAX / 8.0, 0.0, 1.0 - 1e-4);
        let vp = c.view_proj(1.0);
        let clip = vp * p.extend(1.0);
        assert!(clip.is_finite() && clip.w > 1e-6);
        assert!(!(clip.x / clip.w).is_finite());
        assert_eq!(c.project(p, 1.0), None);
        assert_eq!(OrbitCamera::project_with_view_projection(vp, p), None);
    }

    #[test]
    fn field_of_view_is_clamped_the_same_way_in_every_mode() {
        for fov in [0.0, -10.0, 1.0, 179.0, 500.0] {
            let c = OrbitCamera { fov, ortho: true, ..OrbitCamera::default() };
            let clamped = OrbitCamera { fov: fov.clamp(5.0, 150.0), ..c };
            assert!(c.proj(1.5).to_cols_array().iter().all(|v| v.is_finite()), "fov {fov}");
            assert_eq!(c.proj(1.5), clamped.proj(1.5), "fov {fov}");
            let (mut panned, mut expected) = (c, clamped);
            panned.pan(0.25, -0.5);
            expected.pan(0.25, -0.5);
            assert_eq!(panned.target, expected.target, "fov {fov}");
            assert_ne!(panned.target, c.target, "fov {fov}");
        }
    }

    #[test]
    fn frame_leaves_the_camera_unchanged_for_a_box_it_cannot_frame() {
        let mut c = OrbitCamera::default();
        c.frame(Vec3::splat(-1.0), Vec3::splat(1.0));
        let framed = c;
        for (lo, hi) in [
            (Vec3::new(f32::NAN, 0.0, 0.0), Vec3::ONE),
            (Vec3::ZERO, Vec3::new(1.0, f32::INFINITY, 1.0)),
            (Vec3::NEG_INFINITY, Vec3::INFINITY),
            (Vec3::splat(-3e38), Vec3::splat(3e38)),
        ] {
            c.frame(lo, hi);
            assert_eq!(c, framed, "{lo} {hi}");
        }
    }

    #[test]
    fn frame_keeps_the_view_finite() {
        let mut c = OrbitCamera::default();
        c.frame(Vec3::splat(-1e15), Vec3::splat(1e15));
        assert!(c.view_proj(1.0).is_finite());
        assert!((c.scene_radius / (1e15 * 3f32.sqrt()) - 1.0).abs() < 1e-4, "{}", c.scene_radius);
        let framed = c;
        for (lo, hi) in [
            // A finite center and distance, with an eye whose distance from the target squares
            // past the f32 range.
            (Vec3::splat(-5e18), Vec3::splat(5e18)),
            // An eye that rounds to a target this far out.
            (Vec3::splat(1e30), Vec3::splat(1e30)),
            // Corners whose sum overflows f32.
            (Vec3::new(1.7e38, -1.0, -1.0), Vec3::new(1.8e38, 1.0, 1.0)),
        ] {
            c.frame(lo, hi);
            assert_eq!(c, framed, "{lo} {hi}");
            assert!(c.view_proj(1.0).is_finite(), "{lo} {hi}");
        }
    }

    #[test]
    fn zoom_keeps_the_view_finite_near_a_far_target() {
        // At the closest zoom the eye is 0.69 from the target, where coordinates of 1e8 are 8 apart.
        let mut c = OrbitCamera::default();
        c.frame(Vec3::splat(1e8 - 8.0), Vec3::splat(1e8 + 8.0));
        assert!(c.view().is_finite());
        c.zoom(10.0);
        assert!(c.view().is_finite(), "distance {}", c.distance);
        assert_ne!(c.eye(), c.target);
        // Zooming out from there works as before.
        let before = c.distance;
        c.zoom(-1.0);
        assert!(c.distance > before);
    }

    #[test]
    fn orthographic_rays_of_a_large_scene_are_finite() {
        // The view-projection of this scene has a determinant that underflows f32.
        let mut c = OrbitCamera { ortho: true, ..OrbitCamera::default() };
        c.frame_with_aspect(Vec3::splat(-1e15), Vec3::splat(1e15), 1.0).unwrap();
        let r = c.ray(Vec2::ZERO, 1.0);
        assert!(r.origin.is_finite() && r.dir.is_finite(), "{r:?}");
        assert!((r.dir - c.forward()).length() < 1e-4, "{r:?}");
        let p = Vec3::new(3e14, -2e14, 1e14);
        let ndc = c.project(p, 1.0).unwrap();
        let r = c.ray(ndc.truncate(), 1.0);
        // The ray passes the point within a millionth of the scene's size.
        let to_p = p - r.origin;
        assert!((to_p - r.dir * to_p.dot(r.dir)).length() < 1e9, "{r:?}");
    }

    #[test]
    fn off_center_rays_of_a_large_scene_leave_the_center() {
        // The near and far points are finite, while the square of their distance overflows f32.
        let mut c = OrbitCamera { pitch: 0.0, ..OrbitCamera::default() };
        c.frame_with_aspect(Vec3::splat(-1e18), Vec3::splat(1e18), 1.0).unwrap();
        let r = c.ray(Vec2::new(0.5, 0.0), 1.0);
        assert!(r.origin.is_finite() && r.dir.is_finite(), "{r:?}");
        assert!((r.dir.length() - 1.0).abs() < 1e-5, "{r:?}");
        assert!(r.dir.dot(c.forward()) < 0.999, "{r:?}");
        let ndc = c.project(r.origin + r.dir * c.distance, 1.0).unwrap();
        assert!((ndc.x - 0.5).abs() < 1e-3 && ndc.y.abs() < 1e-3, "{ndc}");
    }
}
