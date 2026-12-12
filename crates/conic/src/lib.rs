#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! Exact plane conics for drawing apps: implicit conics and pencils of conics, exact
//! intersections of lines, circles and ellipses with ellipses, and the exact closest point on an
//! ellipse or elliptical arc.
//!
//! A conic is `a·x² + b·xy + c·y² + d·x + e·y + f = 0` ([`Conic`]). Two conics are intersected
//! through their pencil `Q1 + λ·Q2`: the values of λ with `det(Q1 + λ·Q2) = 0` (a cubic) give
//! degenerate members, pairs of lines through the common points, so the quartic problem becomes
//! line–conic problems, which are quadratics.
//!
//! Ellipses use the DXF convention ([`Ellipse`]): a centre, the major semi-axis vector, the ratio
//! of minor to major, and a parameter sweep from `start` to `end`, counter-clockwise. Points are
//! `x`, `y` in any units with y up; a y-down app gets the same results with its sweep read
//! clockwise.
//!
//! Numerics: intersections are solved after the affine map that takes one ellipse to the unit
//! circle, with the other conic rescaled to a largest coefficient of 1, a conditioning step that
//! keeps results exact to about 1e-9 of the curves' size at 1e6–1e7 coordinates. It is not a bound
//! on every intermediate coefficient, and [`Conic::from_circle`] works in world coordinates.
//! Candidate points are polished by Newton's method on both equations and kept only when both
//! residuals are small.
//!
//! Nothing here panics: non-finite or degenerate input gives no points, or `None`. What an app
//! does for a degenerate ellipse (for example a tessellated fallback) is the app's choice.

mod conic;

pub use conic::{
    Conic, circle_ellipse, ellipse_arc_closest_param, ellipse_arcs, ellipse_closest_param, ellipse_ellipse, line_ellipse, on_ellipse_arc,
};

use std::f64::consts::TAU;
use std::ops::{Add, Div, Mul, Neg, Sub};

/// Length below which an axis counts as degenerate.
pub const EPS: f64 = 1e-9;

/// A point or vector in the plane.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f64,
    pub y: f64,
}

impl Vec2 {
    /// The origin.
    pub const ZERO: Vec2 = Vec2 { x: 0.0, y: 0.0 };

    /// The vector `(x, y)`.
    pub const fn new(x: f64, y: f64) -> Self {
        Vec2 { x, y }
    }
    /// Dot product.
    pub fn dot(self, o: Vec2) -> f64 {
        self.x * o.x + self.y * o.y
    }
    /// z of the 3D cross product.
    pub fn cross(self, o: Vec2) -> f64 {
        self.x * o.y - self.y * o.x
    }
    /// Length, without overflowing the squares of large components.
    pub fn len(self) -> f64 {
        self.x.hypot(self.y)
    }
    /// Squared length.
    pub fn len2(self) -> f64 {
        self.dot(self)
    }
    /// Distance to `o`.
    pub fn dist(self, o: Vec2) -> f64 {
        (self - o).len()
    }
    /// The vector turned a quarter turn counter-clockwise.
    pub fn perp(self) -> Vec2 {
        Vec2::new(-self.y, self.x)
    }
    /// The vector turned by `a` radians counter-clockwise.
    pub fn rotate(self, a: f64) -> Vec2 {
        let (s, c) = a.sin_cos();
        Vec2::new(self.x * c - self.y * s, self.x * s + self.y * c)
    }
    /// True when both components are finite.
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

impl Add for Vec2 {
    type Output = Vec2;
    fn add(self, o: Vec2) -> Vec2 {
        Vec2::new(self.x + o.x, self.y + o.y)
    }
}

impl Sub for Vec2 {
    type Output = Vec2;
    fn sub(self, o: Vec2) -> Vec2 {
        Vec2::new(self.x - o.x, self.y - o.y)
    }
}

impl Neg for Vec2 {
    type Output = Vec2;
    fn neg(self) -> Vec2 {
        Vec2::new(-self.x, -self.y)
    }
}

impl Mul<f64> for Vec2 {
    type Output = Vec2;
    fn mul(self, s: f64) -> Vec2 {
        Vec2::new(self.x * s, self.y * s)
    }
}

impl Div<f64> for Vec2 {
    type Output = Vec2;
    fn div(self, s: f64) -> Vec2 {
        Vec2::new(self.x / s, self.y / s)
    }
}

/// An ellipse or elliptical arc: `center + major·cos t + minor·sin t` for `t` on the
/// counter-clockwise sweep from `start` to `end`, with `minor = major.perp() · ratio`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ellipse {
    pub center: Vec2,
    /// The major semi-axis as a vector from the centre.
    pub major: Vec2,
    /// Minor over major semi-axis length; a negative ratio mirrors the minor axis.
    pub ratio: f64,
    pub start: f64,
    pub end: f64,
}

impl Ellipse {
    /// A full ellipse (`start = 0`, `end = 2π`).
    pub fn full(center: Vec2, major: Vec2, ratio: f64) -> Self {
        Ellipse { center, major, ratio, start: 0.0, end: TAU }
    }
    /// True when the ends are finite and the sweep is a whole turn: `end − start` a non-zero
    /// multiple of 2π up to rounding, as [`Ellipse::full`] makes it. A short or almost full arc
    /// keeps its gap.
    pub fn is_full(&self) -> bool {
        self.start.is_finite() && self.end.is_finite() && ccw_sweep(self.start, self.end) == TAU
    }
    /// The minor semi-axis as a vector from the centre.
    pub fn minor(&self) -> Vec2 {
        self.major.perp() * self.ratio
    }
    /// The point at parameter `t`.
    pub fn at_param(&self, t: f64) -> Vec2 {
        self.center + self.major * t.cos() + self.minor() * t.sin()
    }
    /// The counter-clockwise sweep from `start` to `end`, in `(0, 2π]`.
    pub fn sweep(&self) -> f64 {
        ccw_sweep(self.start, self.end)
    }
    /// The point of the ellipse or elliptical arc nearest to `p` (see [`ellipse_arc_closest_param`]);
    /// `None` for a degenerate or non-finite ellipse or point.
    pub fn closest(&self, p: Vec2) -> Option<Vec2> {
        let q = self.at_param(ellipse_arc_closest_param(self, p)?);
        q.is_finite().then_some(q)
    }
}

/// An angle normalised to `[0, 2π)`; non-finite angles give 0.
pub fn norm_angle(a: f64) -> f64 {
    if !a.is_finite() {
        return 0.0;
    }
    let r = a.rem_euclid(TAU);
    if r >= TAU { 0.0 } else { r }
}

/// How far `end − start` can be from a non-zero multiple of 2π and still be a whole turn: the
/// rounding of `start + 2π` (per turn).
const FULL_TURN_SLACK: f64 = 8.0 * f64::EPSILON * TAU;

/// Counter-clockwise sweep from `start` to `end`, in `(0, 2π]`. Equal ends, or ends a non-zero
/// whole number of turns apart up to rounding, give a whole turn; every other sweep, however short
/// or long, is kept, so an arc from 0 to 1e-14 stays an arc. Non-finite ends give 0.
pub fn ccw_sweep(start: f64, end: f64) -> f64 {
    if !(start.is_finite() && end.is_finite()) {
        return 0.0;
    }
    let d = end - start;
    let turns = (d / TAU).round();
    if d == 0.0 || (turns != 0.0 && (d - turns * TAU).abs() <= FULL_TURN_SLACK * turns.abs()) {
        return TAU;
    }
    match norm_angle(d) {
        s if s > 0.0 => s,
        _ => TAU,
    }
}

/// True when angle `a` lies on the counter-clockwise sweep from `start` to `end`, ends included.
/// Never true for a non-finite angle or end.
pub fn angle_in_sweep(a: f64, start: f64, end: f64) -> bool {
    if !(a.is_finite() && start.is_finite() && end.is_finite()) {
        return false;
    }
    let sweep = ccw_sweep(start, end);
    let d = norm_angle(a - start);
    d <= sweep + 1e-12 || (TAU - d) < 1e-12
}
