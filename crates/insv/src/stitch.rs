//! Factory-calibrated projection of two square fisheyes into a 2:1 panorama.
//! Geometry follows the lens convention used by hatharry in FilmCraft #5186.
//! A coarse grid is sufficient for the smooth optical warp. Interpolate the
//! coordinates before sampling, so the grid never reduces image detail.
use crate::Lens;
use rayon::prelude::*;
use std::f64::consts::{PI, TAU};

const STEP: usize = 4;
type Node = [f32; 5];

/// Image-independent map, shared by all frames from a recording.
pub struct Projection {
    side: usize,
    width: usize,
    grid: Vec<Node>,
}

fn project(l: Lens, rear: bool, ray: [f64; 3]) -> Option<[f32; 2]> {
    let [x, y, z] = ray;
    // Sensor roll is already compensated in the encoded picture.
    let (sp, cp) = l.pitch.to_radians().sin_cos();
    let (sy, cy) = l.yaw.to_radians().sin_cos();
    let sign = if rear { -1. } else { 1. };
    let depth = sp * y + cp * z;
    let denom = l.xi + sign * (cy * depth - sy * x);
    let u = sign * (cy * x + sy * depth) / denom;
    let v = (cp * y - sp * z) / denom;
    let r = u * u + v * v;
    let radial = 1. + r * (l.k1 + r * (l.k2 + r * l.k3));
    let px = l.cx + l.fx * (u * radial + 2. * l.p1 * u * v + l.p2 * (r + 2. * u * u));
    let py = l.cy + l.fy * (v * radial + 2. * l.p2 * u * v + l.p1 * (r + 2. * v * v));
    let xy = [px as f32, py as f32];
    xy.iter().all(|v| v.is_finite()).then_some(xy)
}

impl Projection {
    /// Output dimensions for a decoded circle. Keep even chroma planes.
    pub fn dimensions(side: u32) -> Option<(u32, u32)> {
        if !(32..=8192).contains(&side) || !side.is_multiple_of(2) {
            return None;
        }
        let w = (side * 4 / 3).clamp(64, 8192) & !15;
        Some((w, w / 2))
    }

    /// Bake once, with at most 41 MiB of coordinate data even at 8K.
    /// Rejects invalid sensor calibration just as the trailer reader does.
    pub fn new(lenses: [Lens; 2], side: u32) -> Option<Self> {
        let (w, h) = Self::dimensions(side)?;
        if !lenses.iter().all(Lens::valid_for_projection) {
            return None;
        }
        let front = lenses[0].scale_to_circle(0, side)?;
        let rear = lenses[1].scale_to_circle(1, side)?;
        let mut grid = Vec::with_capacity((w as usize / STEP + 1) * (h as usize / STEP + 1));
        for y in (0..=h).step_by(STEP) {
            let (radius, down) = (PI * f64::from(y) / f64::from(h)).sin_cos();
            for x in (0..=w).step_by(STEP) {
                let (sx, cx) = (TAU * f64::from(x) / f64::from(w) - PI).sin_cos();
                let ray = [radius * sx, -down, radius * cx];
                let [ax, ay] = project(front, false, ray)?;
                let [bx, by] = project(rear, true, ray)?;
                // Blend across a narrow band around the plane between the lenses.
                let t = (0.5 + ray[2] * 12.).clamp(0., 1.);
                grid.push([ax, ay, bx, by, (t * t * (3. - 2. * t)) as f32]);
            }
        }
        Some(Self { side: side as usize, width: w as usize, grid })
    }

    /// Stitch a full-resolution plane or one subsampled by two in both axes.
    pub fn plane<T>(&self, front: &[T], rear: &[T], half: bool) -> Option<Vec<T>>
    where
        T: Copy + Sync + Send + Into<u16> + TryFrom<u16> + Default,
    {
        let scale = if half { 2 } else { 1 };
        let size = self.side / scale;
        let w = self.width / scale;
        if front.len() != size * size || rear.len() != size * size {
            return None;
        }
        let stride = self.width / STEP + 1;
        let step = STEP / scale;
        let mut out = vec![T::default(); w * (w / 2)];
        out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            let fy = ((y % step) as f32 + 0.5) / step as f32;
            let sample = |src: &[T], x: f32, y: f32| {
                let coord = |a: f32| (a / scale as f32 - 0.5).clamp(0., (size - 1) as f32);
                let (x, y) = (coord(x), coord(y));
                let (ix, iy) = ((x as usize).min(size - 2), (y as usize).min(size - 2));
                let at = iy * size + ix;
                let get = |i: usize| f32::from(src[i].into());
                let line = |i| mix(get(i), get(i + 1), x - ix as f32);
                mix(line(at), line(at + size), y - iy as f32)
            };
            for (x, pixel) in row.iter_mut().enumerate() {
                let fx = ((x % step) as f32 + 0.5) / step as f32;
                let i = y / step * stride + x / step;
                let coord = |k: usize| {
                    let line = |j: usize| mix(self.grid[j][k], self.grid[j + 1][k], fx);
                    mix(line(i), line(i + stride), fy)
                };
                let weight = coord(4);
                let a = || sample(front, coord(0), coord(1));
                let b = || sample(rear, coord(2), coord(3));
                let value = if weight <= 0. {
                    b()
                } else if weight >= 1. {
                    a()
                } else {
                    mix(b(), a(), weight)
                };
                *pixel = T::try_from(value.round() as u16).unwrap_or_default();
            }
        });
        Some(out)
    }
}
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
