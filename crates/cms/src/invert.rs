//! Numerical inversion of an RGB `AToB` table, for profiles that have no `BToA` table.
//!
//! The inverse is sampled into a 3-input table indexed by v4-encoded Lab, one damped Newton solve
//! per node. Lab spaces the nodes evenly in perceived colour, so the table stays accurate near
//! black even when the PCS is XYZ. Each Newton step is clamped per channel to the device cube, so
//! a colour the device cannot reproduce ends on the clamped solution of that step, not on a
//! least-squares minimum on the cube face.

use crate::clut::Clut;
use crate::math::{self, Mat3};
use crate::pipeline::{Pipeline, Stage};
use crate::profile::Pcs;
use crate::{CmsError, Curve};

/// Nodes per axis of the inverse table.
const GRID: usize = 33;
/// Most Newton steps per node.
const ITERATIONS: usize = 24;
/// Finite-difference step for the Jacobian. A power of two, and wide enough that `f32`
/// rounding in the forward pipeline stays far below the difference it measures.
const STEP: f64 = 1.0 / 128.0;
/// Squared Lab distance (ΔE*ab²) at which a solve counts as converged.
const CONVERGED: f64 = 1e-4;

type Vec3 = [f64; 3];

/// Device RGB → CIE Lab through an `AToB` pipeline, evaluated in `f32` like every pipeline.
struct Forward {
    pipe: Pipeline,
    xyz: bool,
}

impl Forward {
    fn lab(&self, rgb: Vec3) -> Vec3 {
        let input = rgb.map(|v| v as f32);
        let mut out = [0.0f32; 3];
        self.pipe.run(&input, &mut out);
        let lab = if self.xyz { math::xyz_to_lab_f32(out.map(|v| v.max(0.0))) } else { out };
        lab.map(f64::from)
    }

    /// Lab difference from `target` at device colour `rgb`.
    fn error(&self, rgb: Vec3, target: Vec3) -> Vec3 {
        let lab = self.lab(rgb);
        [lab[0] - target[0], lab[1] - target[1], lab[2] - target[2]]
    }

    /// Jacobian of the Lab result at `rgb`, given the error `e` there: one-sided differences,
    /// pointing inward at the faces of the device cube.
    fn jacobian(&self, rgb: Vec3, e: Vec3, target: Vec3) -> Mat3 {
        let columns: [Vec3; 3] = std::array::from_fn(|c| {
            let d = if rgb[c] + STEP <= 1.0 { STEP } else { -STEP };
            let mut y = rgb;
            y[c] += d;
            let ey = self.error(y, target);
            [0, 1, 2].map(|r| (ey[r] - e[r]) / d)
        });
        std::array::from_fn(|r| std::array::from_fn(|c| columns[c][r]))
    }

    /// Device colour whose result matches the Lab colour `target`, found from `seed` by
    /// [`Forward::newton`]. A solve that stalls (see [`Forward::newton`]: a flat or nearly flat
    /// toe or shoulder of an input curve) is retried from points on the grey diagonal, and the
    /// closest result is kept. Also returns whether that result still stalled.
    fn solve(&self, target: Vec3, seed: Vec3) -> (Vec3, bool) {
        let mut best = self.newton(target, seed);
        for k in 1..8u8 {
            if !best.2 || best.1 < CONVERGED {
                break;
            }
            let next = self.newton(target, [f64::from(k) / 8.0; 3]);
            if next.1 < best.1 {
                best = next;
            }
        }
        (best.0, best.2)
    }

    /// Damped Newton steps from `seed`, clamped to the device cube. If `target` is out of gamut,
    /// the result is the clamped solution of the last step that lowered the error. Returns the
    /// result, its squared error, and whether the solve stalled short of `target`: on a singular
    /// Jacobian (every probe around the result gives the same colour), or on a nearly flat region
    /// that no damped step can leave (see the comment at the line search).
    fn newton(&self, target: Vec3, seed: Vec3) -> (Vec3, f64, bool) {
        let norm = |e: Vec3| e[0] * e[0] + e[1] * e[1] + e[2] * e[2];
        let mut x = seed.map(|v| v.clamp(0.0, 1.0));
        let mut e = self.error(x, target);
        for i in 0..ITERATIONS {
            if norm(e) < CONVERGED {
                break;
            }
            let Some(inverse) = math::invert(&self.jacobian(x, e, target)) else { return (x, norm(e), true) };
            let dx = math::apply(&inverse, e);
            // Damped step: halve it until the error drops.
            let mut t = 1.0;
            let mut next = None;
            let mut last = x;
            for _ in 0..8 {
                let y = [0, 1, 2].map(|i| (x[i] - t * dx[i]).clamp(0.0, 1.0));
                let ey = self.error(y, target);
                if norm(ey) < norm(e) {
                    next = Some((y, ey));
                    break;
                }
                last = y;
                t *= 0.5;
            }
            let Some((y, ey)) = next else {
                // No damped step lowers the error. Near a clamped solution (an out-of-gamut
                // target) the smallest step usually stays close to `x`. If even that step (1/128
                // of the Newton step) still lands on a face of the cube that `x` is not on, the
                // slope at `seed` may be nearly flat and the step overshoots across the cube:
                // count that as a stall, but only on the first step. This rule usually stays
                // close to the seed for out-of-gamut targets. When a retry does run, the closest
                // result is kept, so that node can only improve.
                let pinned = (0..3).any(|c| last[c] != x[c] && (last[c] == 0.0 || last[c] == 1.0));
                return (x, norm(e), i == 0 && pinned);
            };
            let gain = norm(e) - norm(ey);
            (x, e) = (y, ey);
            if gain < CONVERGED {
                break;
            }
        }
        (x, norm(e), false)
    }
}

/// Inner endpoints of the exact flat runs at either end of a sampled input curve.
fn table_plateau_edges(curve: &Curve) -> Option<(f32, f32)> {
    let Curve::Table(values) = curve else { return None };
    let (first, last) = (*values.first()?, *values.last()?);
    let lo = values.iter().position(|v| *v != first)?.checked_sub(1)?;
    let hi = values.iter().rposition(|v| *v != last)? + 1;
    let end = values.len() - 1;
    (lo < hi && (lo > 0 || hi < end)).then(|| {
        let (lo, hi, end) = (lo as f32, hi as f32, end as f32);
        let (start_edge, end_edge) = (lo / end, hi / end);
        // The table evaluator multiplies by the interval count. If rounding goes
        // past the flat samples, the adjacent float on the inside keeps their value.
        let start_edge = if start_edge * end > lo { start_edge.next_down() } else { start_edge };
        let end_edge = if end_edge * end < hi { end_edge.next_up() } else { end_edge };
        (start_edge, end_edge)
    })
}

/// Stages that map the float PCS of `pcs` to device RGB, by inverting the stages `forward`
/// (device RGB → float PCS) of a three-channel `AToB` table.
pub(crate) fn invert_a2b(forward: Vec<Stage>, pcs: Pcs) -> Result<Vec<Stage>, CmsError> {
    let pipe = Pipeline::new(3, forward)?;
    if pipe.outputs() != 3 {
        return Err(CmsError::Unsupported(format!("RGB AToB table with {} PCS channels", pipe.outputs())));
    }
    let f = Forward { pipe, xyz: pcs == Pcs::Xyz };
    let input_curves = match f.pipe.stages().first() {
        Some(Stage::Curves(curves)) => curves.as_slice(),
        _ => &[],
    };
    let plateau_edges: [Option<(f32, f32)>; 3] = std::array::from_fn(|i| input_curves.get(i).and_then(table_plateau_edges));
    // Nodes arrive with the last axis fastest, so each solve starts from the solution of the
    // node before it, or of the first node of the row or plane it begins. A solution stuck on a
    // flat region is not passed on as a seed.
    let (mut prev, mut row, mut plane) = ([0.5; 3], [0.5; 3], [0.5; 3]);
    let mut clut = Clut::sample(vec![GRID; 3], 3, |u, out| {
        let target = [f64::from(u[0]) * 100.0, f64::from(u[1]) * 255.0 - 128.0, f64::from(u[2]) * 255.0 - 128.0];
        let seed = if u[2] > 0.0 {
            prev
        } else if u[1] > 0.0 {
            row
        } else if u[0] > 0.0 {
            plane
        } else {
            [0.5; 3]
        };
        let (x, stuck) = f.solve(target, seed);
        if !stuck {
            prev = x;
            if u[2] <= 0.0 {
                row = x;
                if u[1] <= 0.0 {
                    plane = x;
                }
            }
        }
        for (i, (o, v)) in out.iter_mut().zip(x).enumerate() {
            let v = v as f32;
            *o = v;
            // Equivalent roots inside a flat run have the same forward colour, but storing an
            // interior one makes interpolation spend part of its next cell inside that run.
            if let Some((lo, hi)) = plateau_edges[i] {
                let edge = v.clamp(lo, hi);
                let curve = &input_curves[i];
                if edge != v && curve.eval(edge).to_bits() == curve.eval(v).to_bits() {
                    *o = edge;
                }
            }
        }
    })?;
    // The table is indexed by Lab, so it interpolates trilinearly like the other Lab-input
    // destination tables (`Profile::pcs_to_device`).
    clut.use_trilinear();
    let mut stages = Vec::with_capacity(3);
    if pcs == Pcs::Xyz {
        stages.push(Stage::XyzToLab);
    }
    stages.push(Stage::EncodeLabV4);
    stages.push(Stage::Clut(clut));
    Ok(stages)
}
