//! craft-conic: exact intersections and closest points against known answers (also at 1e6–1e7
//! coordinates), tangencies, brute force on random ellipses, and hostile input.
//!
//! The random sweeps run every case on nightly and 1/N of them under `CRAFT_HOSTILE_DIVISOR=N`
//! (pull requests).

mod closest;
mod conics;
mod hostile;
mod intersect;

use craft_conic::{Ellipse, Vec2};
use std::f64::consts::TAU;

/// A fixed-seed xorshift64* generator, so a failing case can be found again.
pub struct Rng(pub u64);

impl Rng {
    /// Next xorshift64* value.
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    /// Uniform in `[lo, hi]`.
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// A random full ellipse near `offset` with axes up to `size`.
    pub fn ellipse(&mut self, offset: Vec2, size: f64) -> Ellipse {
        let center = offset + Vec2::new(self.range(-size, size), self.range(-size, size));
        let ang = self.range(0.0, TAU);
        let len = self.range(0.2 * size, size);
        Ellipse::full(center, Vec2::new(ang.cos(), ang.sin()) * len, self.range(0.15, 1.0))
    }
}

/// `full` cases on nightly, a fraction of them under `CRAFT_HOSTILE_DIVISOR` (at least `min`).
pub fn budget(full: usize, min: usize) -> usize {
    (full / craft_testkit::hostile::divisor().max(1)).max(min)
}

/// True when two points are within `tol`.
pub fn close(a: Vec2, b: Vec2, tol: f64) -> bool {
    a.dist(b) <= tol
}

/// Asserts that two point sets match one to one within `tol`, in any order: each expected point
/// takes a distinct computed point within `tol`.
pub fn assert_points(got: Vec<Vec2>, want: &[Vec2], tol: f64) {
    assert_eq!(got.len(), want.len(), "got {got:?}, want {want:?}");
    let mut used = vec![false; got.len()];
    for w in want {
        let hit = got.iter().enumerate().position(|(i, g)| !used[i] && close(*g, *w, tol));
        let Some(i) = hit else { panic!("no computed point within {tol} of {w:?} in {got:?}") };
        used[i] = true;
    }
}

/// Just the points of `(point, t1, t2)` results.
pub fn points(v: Vec<(Vec2, f64, f64)>) -> Vec<Vec2> {
    v.into_iter().map(|(p, _, _)| p).collect()
}
