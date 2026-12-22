//! The circle that touches a curve at one of its points with the curve's curvature there (its
//! osculating circle): the circle the curve bends along at that point.

use kurbo::{CubicBez, ParamCurve, ParamCurveDeriv, Point, Vec2};

use crate::{AnchorKind, SubPath};

/// Why no circle matches a curve at a point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoCircle {
    /// The curve is straight there (a straight segment, or the turn of an S curve): the circle
    /// would have no end.
    Straight,
    /// The curve has no single direction there: a cusp, a handle drawn back onto its anchor, or a
    /// segment with no length.
    Cusp,
    /// Two segments meet at an anchor at an angle: the path has no single direction there.
    Corner,
}

/// The circle that touches a curve at one point and bends as the curve does there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurvatureCircle {
    /// The point where the circle touches the curve.
    pub at: Point,
    pub center: Point,
    pub radius: f64,
    /// The segment is the usual cubic of a circular arc of 90° or less ([`circular_arc`]), and the
    /// circle has that arc's own radius rather than the cubic's curvature at the point.
    pub nominal: bool,
}

/// Largest turn (radians) of an arc that [`circular_arc`] takes: a quarter turn.
const MAX_ARC: f64 = std::f64::consts::FRAC_PI_2 * (1.0 + 1e-9);
/// How far apart (as a share of the radius) the arc's two ends may lie from its center.
const RADIUS_TOL: f64 = 1e-4;
/// How far each handle's length may differ from the circular arc's (as a share of it).
const HANDLE_TOL: f64 = 1e-3;
/// Below this sine of the angle between the curve's first two derivatives, the curve is straight.
const STRAIGHT_SIN: f64 = 1e-10;
/// Below this share of the control polygon's length, the curve's direction is not defined.
const CUSP_SHARE: f64 = 1e-9;
/// At or below this share of the control polygon's length, the least speed of a segment between
/// two teeth of its comb makes it stop there: a cusp, or a point rounded off a cusp.
const STOP_SHARE: f64 = 1e-3;
/// The largest turn (radians) at an anchor not marked smooth that still counts as smooth: half a
/// degree, which takes in handles rounded to a few decimals in imported files.
const SMOOTH_TURN: f64 = 0.5 * std::f64::consts::PI / 180.0;

/// The circle that touches segment `c` at `t` (0 to 1) with its curvature there, on the side the
/// segment bends toward, or on the other side with `convex`. A segment that is the usual cubic of
/// a circular arc of 90° or less gives a circle of that arc's radius: on the concave side it is the
/// arc's own circle, and it touches the arc's circle at the point nearest `c` at `t`; on the convex
/// side it touches `c` at `t`, its center one radius out from there. A `t` outside 0 to
/// 1 and a segment whose points are not finite give [`NoCircle::Cusp`].
pub fn curvature_circle(c: CubicBez, t: f64, convex: bool) -> Result<CurvatureCircle, NoCircle> {
    curvature_circle_with(c, t, convex, true)
}

/// [`curvature_circle`], with `arcs` off giving the cubic's own curvature at `t` on the cubic of a
/// circular arc too.
pub fn curvature_circle_with(c: CubicBez, t: f64, convex: bool, arcs: bool) -> Result<CurvatureCircle, NoCircle> {
    let finite = [c.p0, c.p1, c.p2, c.p3].iter().all(|p| p.is_finite());
    if !finite || !(0.0..=1.0).contains(&t) {
        return Err(NoCircle::Cusp);
    }
    let at = c.eval(t);
    let (center, radius, nominal) = match circular_arc(c).filter(|_| arcs) {
        Some((center, radius)) => {
            let out = at - center;
            let len = out.hypot();
            if len == 0.0 || !len.is_finite() {
                return Err(NoCircle::Cusp);
            }
            if convex {
                // One radius out from `at`, so the circle touches the segment at `at` even where
                // the cubic strays a little from the arc's circle.
                return Ok(CurvatureCircle { at, center: at + out * (radius / len), radius, nominal: true });
            }
            // The point of the arc's circle nearest `at`: the circle touches the segment there.
            let on = center + out * (radius / len);
            return Ok(CurvatureCircle { at: on, center, radius, nominal: true });
        }
        None => {
            let (center, radius) = osculating(c, t)?;
            (center, radius, false)
        }
    };
    let center = if convex { at + (at - center) } else { center };
    Ok(CurvatureCircle { at, center, radius, nominal })
}

/// [`curvature_circle`] at `t` on segment `seg` of `sp`. At an end of the segment where it meets
/// the next or previous segment at a corner, the path has no single direction: that is a
/// [`NoCircle::Corner`]. A segment `sp` lacks is a [`NoCircle::Cusp`]. Segments with no length
/// between the two are passed over, and a closed subpath with one segment of length meets itself.
/// The anchor is smooth when it is marked smooth, with both handles pulled out and no segment of no
/// length passed over to reach it, and the path turns there by less than 90°, or when
/// the two segments leave it within `SMOOTH_TURN` of one direction.
pub fn curvature_circle_on(sp: &SubPath, seg: usize, t: f64, convex: bool) -> Result<CurvatureCircle, NoCircle> {
    curvature_circle_on_with(sp, seg, t, convex, true)
}

/// [`curvature_circle_on`] with [`curvature_circle_with`]'s `arcs`.
pub fn curvature_circle_on_with(sp: &SubPath, seg: usize, t: f64, convex: bool, arcs: bool) -> Result<CurvatureCircle, NoCircle> {
    let n = sp.segment_count();
    if seg >= n {
        return Err(NoCircle::Cusp);
    }
    let c = sp.segment(seg);
    let corner = if start_direction(c) == Vec2::ZERO {
        false
    } else if t == 0.0 {
        neighbor(sp, seg, false).is_some_and(|(prev, skipped)| !smooth(sp, seg, skipped, end_direction(prev), start_direction(c)))
    } else if t == 1.0 {
        neighbor(sp, seg, true).is_some_and(|(next, skipped)| !smooth(sp, (seg + 1) % n, skipped, end_direction(c), start_direction(next)))
    } else {
        false
    };
    if corner {
        return Err(NoCircle::Corner);
    }
    curvature_circle_with(c, t, convex, arcs)
}

/// The nearest segment with length before (or with `forward`, after) segment `seg`, and whether
/// segments with no length lay between; `None` at an open end of the subpath. In a closed subpath
/// whose only segment with length is `seg`, that is `seg` itself.
fn neighbor(sp: &SubPath, seg: usize, forward: bool) -> Option<(CubicBez, bool)> {
    let n = sp.segment_count();
    for k in 1..=n {
        let i = if forward { (seg + k < n || sp.closed).then(|| (seg + k) % n)? } else { (seg >= k || sp.closed).then(|| (seg + n - k) % n)? };
        let s = sp.segment(i);
        if start_direction(s) != Vec2::ZERO {
            return Some((s, k > 1));
        }
    }
    None
}

/// Is the join at anchor `anchor` smooth: marked smooth (with no segment of no length passed
/// over) with the directions `a` into it and `b` out of it less than 90° apart, or `a` and `b` the
/// same within [`SMOOTH_TURN`]?
fn smooth(sp: &SubPath, anchor: usize, skipped: bool, a: Vec2, b: Vec2) -> bool {
    let marked = !skipped && sp.anchors.get(anchor).is_some_and(|an| an.kind == AnchorKind::Smooth && an.has_in() && an.has_out());
    if length(a) <= 0.0 || length(b) <= 0.0 {
        return false;
    }
    let (a, b) = (unit(a), unit(b));
    a.dot(b) > 0.0 && (marked || a.cross(b).abs() <= SMOOTH_TURN.sin())
}

/// The length of `v`, with no overflow or underflow from squaring its coordinates.
fn length(v: Vec2) -> f64 {
    v.x.hypot(v.y)
}

/// `v` scaled to length 1, with no overflow or underflow from squaring its coordinates. `v` must
/// have a nonzero, finite length.
fn unit(v: Vec2) -> Vec2 {
    let v = divide(v, v.x.abs().max(v.y.abs()));
    divide(v, v.hypot())
}

/// `v` divided by `by` one coordinate at a time. `Vec2 / f64` multiplies by the reciprocal, which
/// overflows when `by` is subnormal.
fn divide(v: Vec2, by: f64) -> Vec2 {
    Vec2::new(v.x / by, v.y / by)
}

/// The length of the control polygon of `c`, computed as [`length`] does.
fn polygon_length(c: CubicBez) -> f64 {
    [c.p1 - c.p0, c.p2 - c.p1, c.p3 - c.p2].into_iter().map(length).sum()
}

/// The direction a segment leaves its first anchor in: toward its first control point that is
/// not on that anchor; zero for a segment with no length.
fn start_direction(c: CubicBez) -> Vec2 {
    [c.p1 - c.p0, c.p2 - c.p0, c.p3 - c.p0].into_iter().find(|v| length(*v) > 0.0).unwrap_or_default()
}

/// The direction a segment reaches its last anchor in, as [`start_direction`] finds it.
fn end_direction(c: CubicBez) -> Vec2 {
    [c.p3 - c.p2, c.p3 - c.p1, c.p3 - c.p0].into_iter().find(|v| length(*v) > 0.0).unwrap_or_default()
}

/// The center and radius of the circle of curvature of `c` at `t`.
fn osculating(c: CubicBez, t: f64) -> Result<(Point, f64), NoCircle> {
    let polygon = c.p0.distance(c.p1) + c.p1.distance(c.p2) + c.p2.distance(c.p3);
    let d = c.deriv().eval(t).to_vec2();
    let dd = c.deriv().deriv().eval(t).to_vec2();
    let speed = d.hypot();
    if polygon <= 0.0 || !polygon.is_finite() {
        return Err(NoCircle::Cusp);
    }
    // All four control points on one line: a straight segment, whatever its handles.
    let (v1, v2, v3) = (c.p1 - c.p0, c.p2 - c.p0, c.p3 - c.p0);
    if [v1.cross(v2), v1.cross(v3), v2.cross(v3)].iter().all(|a| a.abs() <= 1e-12 * polygon * polygon) {
        return Err(NoCircle::Straight);
    }
    if speed <= CUSP_SHARE * polygon {
        return Err(NoCircle::Cusp);
    }
    let cross = d.cross(dd);
    if cross.abs() <= STRAIGHT_SIN * speed * dd.hypot().max(polygon) {
        return Err(NoCircle::Straight);
    }
    // The center lies along the normal toward the side the curve turns to, `|d|² / cross` of the
    // normal `(-d.y, d.x)` away: its length is the radius, `|d|³ / |cross|`.
    let center = c.eval(t) + Vec2::new(-d.y, d.x) * (d.hypot2() / cross);
    let radius = speed.powi(3) / cross.abs();
    if !center.is_finite() || !radius.is_finite() {
        return Err(NoCircle::Straight);
    }
    Ok((center, radius))
}

/// The center and radius of the circular arc `c` draws, when it is the usual cubic of an arc of
/// 90° or less: its two ends are the same distance from the point where the lines square to its
/// handles meet, and each handle is `4/3 · tan(θ/4)` of the radius long for an arc of θ, pointing
/// along the arc.
pub fn circular_arc(c: CubicBez) -> Option<(Point, f64)> {
    let (d0, d3, chord) = (c.p1 - c.p0, c.p3 - c.p2, c.p3 - c.p0);
    let (l0, l3) = (d0.hypot(), d3.hypot());
    let usable = |v: f64| v.is_finite() && v != 0.0;
    if !usable(l0) || !usable(l3) || !usable(chord.hypot()) || d0.dot(chord) <= 0.0 || d3.dot(chord) <= 0.0 {
        return None;
    }
    // The ends' normals: p0 + s·n0 = p3 + u·n3.
    let (n0, n3) = (Vec2::new(-d0.y, d0.x), Vec2::new(-d3.y, d3.x));
    let den = n0.cross(n3);
    if den.abs() <= 1e-12 * l0 * l3 {
        return None;
    }
    let center = c.p0 + n0 * (chord.cross(n3) / den);
    let (r0, r3) = (c.p0.distance(center), c.p3.distance(center));
    let radius = (r0 + r3) / 2.0;
    if !center.is_finite() || !usable(radius) || (r0 - r3).abs() > RADIUS_TOL * radius {
        return None;
    }
    let (a, b) = (c.p0 - center, c.p3 - center);
    let turn = a.cross(b).abs().atan2(a.dot(b));
    if turn.is_nan() || turn <= 0.0 || turn > MAX_ARC {
        return None;
    }
    let handle = 4.0 / 3.0 * (turn / 4.0).tan() * radius;
    ((l0 - handle).abs() <= HANDLE_TOL * handle && (l3 - handle).abs() <= HANDLE_TOL * handle).then_some((center, radius))
}

/// One tooth of a curvature comb: it starts on the curve at `at` and ends at `tip`, along the
/// curve's normal on the side away from its center of curvature, `scale` times the curvature long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CombTooth {
    pub at: Point,
    pub tip: Point,
    /// The first tooth of the comb, the first after a point or segment that has no tooth, the
    /// first at or after a point where the segment stops or nearly stops, or the first after an
    /// anchor where the path turns back on itself: a line through the tips starts again here.
    pub start: bool,
    /// The index of the segment the tooth sits on.
    pub segment: usize,
}

/// The most teeth a curvature comb draws in all.
pub const MAX_COMB_TEETH: usize = 20_000;

/// Does the direction `next` head back against the direction `previous`? A right angle
/// whose dot product rounds a little below zero does not count.
fn turns_back(previous: Vec2, next: Vec2) -> bool {
    unit(previous).dot(unit(next)) < -1e-9
}

/// Does segment `c` stop from `t0` to `t1`, ends included: is its speed, where it is least there,
/// at most [`STOP_SHARE`] of `size`, the length of its control polygon? A turn alone does not
/// count as a stop. A tooth that falls on a stop has no line to either side.
fn stops_between(c: CubicBez, t0: f64, t1: f64, size: f64) -> bool {
    StopSearch::new(c.deriv(), size).between(t0, t1)
}

/// The derivative and stationary-speed interval partitions of one segment, shared by its teeth.
struct StopSearch {
    d: kurbo::QuadBez,
    coefficients: [f64; 4],
    cuts: [Option<f64>; 2],
}

impl StopSearch {
    fn new(d: kurbo::QuadBez, size: f64) -> Self {
        // The caller has a finite tooth with nonzero speed, so `size` is positive and finite.
        // Divide before forming coefficients or dot products to avoid overflow and underflow.
        // In these units the speed threshold is STOP_SHARE, independent of coordinate scale.
        let d = kurbo::QuadBez::new(
            divide(d.p0.to_vec2(), size).to_point(),
            divide(d.p1.to_vec2(), size).to_point(),
            divide(d.p2.to_vec2(), size).to_point(),
        );
        // The derivative in powers of t: a·t² + b·t + q0.
        let (q0, q1, q2) = (d.p0.to_vec2(), d.p1.to_vec2(), d.p2.to_vec2());
        let (a, b) = (q0 - q1 * 2.0 + q2, (q1 - q0) * 2.0);
        // Stationary speeds occur where the derivative is perpendicular to its derivative, 2a·t + b:
        // at the roots of g(t) = g0 + g1·t + g2·t² + g3·t³.
        let (g0, g1, g2, g3) = (b.dot(q0), b.hypot2() + 2.0 * a.dot(q0), 3.0 * a.dot(b), 2.0 * a.hypot2());
        // g is monotonic between the roots of its derivative, so each piece of the interval between
        // them holds at most one root of g. Bisection finds it even when g is nearly of lower degree,
        // where a closed-form cubic solve can return a root far from the true one.
        let mut cuts = kurbo::common::solve_quadratic(g1, 2.0 * g2, 3.0 * g3);
        cuts.sort_by(f64::total_cmp);
        let mut partition = [None; 2];
        for (slot, root) in partition.iter_mut().zip(cuts) {
            *slot = Some(root);
        }
        Self { d, coefficients: [g0, g1, g2, g3], cuts: partition }
    }

    fn between(&self, t0: f64, t1: f64) -> bool {
        let slow = |t: f64| self.d.eval(t).to_vec2().hypot() <= STOP_SHARE;
        if slow(t0) || slow(t1) {
            return true;
        }
        let [g0, g1, g2, g3] = self.coefficients;
        let g = |t: f64| ((g3 * t + g2) * t + g1) * t + g0;
        let cuts = self.cuts.iter().flatten().copied().filter(|t| *t > t0 && *t < t1);
        let mut lo = t0;
        for hi in cuts.chain([t1]) {
            if slow(hi) {
                return true;
            }
            let (mut l, mut h) = (lo, hi);
            let rising = g(l) < 0.0;
            if rising != (g(h) < 0.0) {
                for _ in 0..64 {
                    let m = 0.5 * (l + h);
                    if m <= l || m >= h {
                        break;
                    }
                    if (g(m) < 0.0) == rising {
                        l = m;
                    } else {
                        h = m;
                    }
                }
                if slow(l) || slow(h) {
                    return true;
                }
            }
            lo = hi;
        }
        false
    }
}

/// The curvature comb of `sp`: `samples` teeth on each segment (at least 2), evenly spaced in `t`
/// from 0 to 1, each `scale` times the signed curvature long ([`CombTooth`]). A straight segment
/// gives teeth of no length, its ends included. A point of a curved segment where it has no
/// direction (a handle drawn back onto its anchor) gives no tooth, and neither does a segment
/// with no length, a segment whose points are not finite, or a `scale` that is not finite. When
/// `samples` teeth on every segment would pass `max_teeth`, every segment gets 2 teeth, and when
/// that would still pass it, only every k-th segment gets teeth, spread along the whole subpath.
/// The line through the tips starts again wherever a segment stops or nearly stops between two
/// of its teeth, their ends included, and at an anchor where the path turns back on itself, at a
/// straight segment as at a curve. A turn between two teeth keeps the line unless the segment
/// slows to the stop threshold. A tooth on a near-stop has no line to either side.
pub fn curvature_comb(sp: &SubPath, samples: usize, scale: f64, max_teeth: usize) -> Vec<CombTooth> {
    let n = sp.segment_count();
    if n == 0 || !scale.is_finite() || max_teeth < 2 {
        return vec![];
    }
    let per = if samples.max(2).saturating_mul(n) <= max_teeth { samples.max(2) } else { 2 };
    let stride = (per * n).div_ceil(max_teeth).max(1);
    let mut teeth = Vec::with_capacity((per * n / stride).min(max_teeth));
    let mut start = true;
    // The direction of the last curved tooth, carried across segments so that a cusp at an
    // anchor also starts a new line through the tips.
    let mut previous_direction: Option<Vec2> = None;
    for seg in (0..n).step_by(stride) {
        if stride > 1 {
            start = true;
            previous_direction = None;
        }
        let c = sp.segment(seg);
        if ![c.p0, c.p1, c.p2, c.p3].iter().all(|p| p.is_finite()) {
            start = true;
            previous_direction = None;
            continue;
        }
        let (d1, d2) = (c.deriv(), c.deriv().deriv());
        // The control polygon's length sets what counts as no speed.
        let size = polygon_length(c);
        let chord = c.p3 - c.p0;
        let line = sp.segment_is_line(seg) && length(chord) > 0.0;
        // The `t` of the segment's last curved tooth: a cusp between it and the next one starts a
        // new line through the tips.
        let mut previous_t: Option<f64> = None;
        let mut stops = None;
        for i in 0..per {
            if teeth.len() >= max_teeth {
                return teeth;
            }
            let t = i as f64 / (per - 1) as f64;
            if line {
                // A line stored with its handles on its anchors has no speed at its ends, but a
                // direction and no curvature all along.
                // A line that turns back on the segment before it is a cusp at their anchor.
                let at = c.eval(t);
                start |= previous_direction.is_some_and(|previous| turns_back(previous, chord));
                previous_direction = Some(chord);
                if !at.is_finite() {
                    start = true;
                    continue;
                }
                teeth.push(CombTooth { at, tip: at, start, segment: seg });
                start = false;
                continue;
            }
            let (v, a) = (d1.eval(t).to_vec2(), d2.eval(t).to_vec2());
            let speed = length(v);
            if speed <= CUSP_SHARE * size || !speed.is_finite() {
                start = true;
                previous_direction = None;
                previous_t = None;
                continue;
            }
            let near_stop = speed / size <= STOP_SHARE;
            start |= near_stop;
            let direction = divide(v, speed);
            // Scale both derivatives by speed before taking their cross product. This is
            // cross(v, a) / speed³ without overflowing the cross product or cubing speed.
            let k = direction.cross(divide(a, speed)) / speed;
            start |= match previous_t {
                Some(t0) => stops.get_or_insert_with(|| StopSearch::new(d1, size)).between(t0, t),
                None => previous_direction.is_some_and(|previous| turns_back(previous, direction)),
            };
            previous_direction = Some(direction);
            previous_t = Some(t);
            let normal = Vec2::new(-direction.y, direction.x);
            let at = c.eval(t);
            let tip = at - normal * (k * scale);
            if !at.is_finite() || !tip.is_finite() {
                start = true;
                previous_direction = None;
                previous_t = None;
                continue;
            }
            teeth.push(CombTooth { at, tip, start, segment: seg });
            // Carry a near-stop at the last tooth across the next segment's anchor too.
            start = near_stop;
        }
    }
    teeth
}

/// Does the line through the tips of `teeth`, the comb of `sp` ([`curvature_comb`]), close where
/// it starts: `sp` is closed, only segments with no length lie between its last tooth and its
/// first across the seam, the two sit on the same point, and the curve does not turn back on itself at its
/// first anchor or stop at either curved endpoint there. A comb that skips segments to keep to
/// its budget does not close across the ones it skipped at the end.
pub fn comb_closes(sp: &SubPath, teeth: &[CombTooth]) -> bool {
    let (Some(first), Some(last)) = (teeth.first(), teeth.last()) else {
        return false;
    };
    let n = sp.segment_count();
    if !sp.closed || teeth.len() < 2 || first.at.distance(last.at) >= 1e-9 {
        return false;
    }
    // Only segments with no length may lie between the last tooth and the first across the seam.
    let no_length = |i: usize| start_direction(sp.segment(i)) == Vec2::ZERO;
    if !(last.segment + 1..n).chain(0..first.segment).all(no_length) {
        return false;
    }
    match ((0..n).rev().find(|&i| !no_length(i)), (0..n).find(|&i| !no_length(i))) {
        (Some(into), Some(out)) => {
            let (a, b) = (sp.segment(into), sp.segment(out));
            // A straight segment's chord, as `curvature_comb` uses it, when the chord has a length.
            let chord = |i: usize, c: CubicBez| Some(c.p3 - c.p0).filter(|v| sp.segment_is_line(i) && length(*v) > 0.0);
            let a = chord(into, a).unwrap_or_else(|| end_direction(a));
            let b = chord(out, b).unwrap_or_else(|| start_direction(b));
            // Lines have a direction at their zero-speed ends; curved endpoints can be stops.
            let stopped = |i, c: CubicBez, t| chord(i, c).is_none() && stops_between(c, t, t, polygon_length(c));
            !stopped(into, sp.segment(into), 1.0) && !stopped(out, sp.segment(out), 0.0) && !turns_back(a, b)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Anchor, shapes};
    use kurbo::Rect;

    fn tooth_len(t: &CombTooth) -> f64 {
        t.at.distance(t.tip)
    }

    /// A circle's comb points away from the center, each tooth `scale` times the cubic's own
    /// curvature at its point ([`curvature_circle_with`] without arcs), all within 3% of
    /// `scale / r` (the usual cubic of a quarter turn strays that little from its circle).
    #[test]
    fn the_comb_of_a_circle_has_teeth_of_one_length() {
        let pd = shapes::ellipse(Rect::new(50.0, 50.0, 250.0, 250.0));
        let sp = &pd.subpaths[0];
        let teeth = curvature_comb(sp, 9, 1000.0, MAX_COMB_TEETH);
        assert_eq!(teeth.len(), 9 * sp.segment_count());
        assert_eq!(teeth.iter().filter(|t| t.start).count(), 1, "one unbroken comb");
        let center = Point::new(150.0, 150.0);
        for (i, t) in teeth.iter().enumerate() {
            let (seg, at) = (i / 9, (i % 9) as f64 / 8.0);
            let r = curvature_circle_with(sp.segment(seg), at, false, false).unwrap().radius;
            assert!((tooth_len(t) * r - 1000.0).abs() < 1e-6, "{t:?} {r}");
            assert!((tooth_len(t) - 10.0).abs() < 0.3, "{t:?}");
            assert!(t.tip.distance(center) > t.at.distance(center), "outward: {t:?}");
        }
    }

    /// A straight line has teeth of no length, its two ends included.
    #[test]
    fn the_comb_of_a_line_is_flat() {
        let sp = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(100.0, 40.0), Point::new(200.0, 0.0)], false);
        let teeth = curvature_comb(&sp, 5, 1000.0, MAX_COMB_TEETH);
        assert_eq!(teeth.len(), 10);
        assert!(teeth.iter().all(|t| tooth_len(t) < 1e-9), "{teeth:?}");
        assert_eq!(teeth[4].at, Point::new(100.0, 40.0), "the corner has a tooth on each side");
    }

    /// Two quarter circles of radius 100 and 50 that meet in one direction: the teeth double in
    /// length at the anchor they share.
    #[test]
    fn the_comb_jumps_where_the_curvature_does() {
        let k = 4.0 / 3.0 * (std::f64::consts::FRAC_PI_8).tan();
        let a0 = Anchor { h_out: Point::new(100.0 * k, 0.0), ..Anchor::corner(Point::new(0.0, 0.0)) };
        let a1 = Anchor {
            h_in: Point::new(100.0, 100.0 - 100.0 * k),
            h_out: Point::new(100.0, 100.0 + 50.0 * k),
            ..Anchor::corner(Point::new(100.0, 100.0))
        };
        let a2 = Anchor { h_in: Point::new(50.0 + 50.0 * k, 150.0), ..Anchor::corner(Point::new(50.0, 150.0)) };
        let sp = SubPath::new(vec![a0, a1, a2], false);
        let teeth = curvature_comb(&sp, 3, 1000.0, MAX_COMB_TEETH);
        assert_eq!(teeth.len(), 6);
        let (before, after) = (tooth_len(&teeth[2]), tooth_len(&teeth[3]));
        assert!((after / before - 2.0).abs() < 1e-9, "{before} {after}");
        assert!((before - 10.0).abs() < 0.3, "{before}");
        assert!(teeth[2].at.distance(teeth[3].at) < 1e-9, "both teeth start on the shared anchor");
        assert_eq!(teeth.iter().filter(|t| t.start).count(), 1, "a smooth anchor keeps one unbroken comb");
    }

    /// Two segments that meet at a cusp on their shared anchor: the first segment ends heading
    /// down and the second starts heading up, so the line through the tips starts again there.
    #[test]
    fn the_comb_breaks_at_a_cusp_on_an_anchor() {
        let a0 = Anchor { h_out: Point::new(0.0, -50.0), ..Anchor::corner(Point::new(0.0, 0.0)) };
        let a1 = Anchor { h_in: Point::new(100.0, -50.0), h_out: Point::new(100.0, -25.0), ..Anchor::corner(Point::new(100.0, 0.0)) };
        let a2 = Anchor { h_in: Point::new(200.0, -25.0), ..Anchor::corner(Point::new(200.0, 0.0)) };
        let sp = SubPath::new(vec![a0, a1, a2], false);
        let teeth = curvature_comb(&sp, 3, 1000.0, MAX_COMB_TEETH);
        assert_eq!(teeth.len(), 6);
        assert_eq!(teeth.iter().map(|t| t.start).collect::<Vec<_>>(), [true, false, false, true, false, false]);
        assert!(!comb_closes(&sp, &teeth), "an open subpath does not close");
    }

    /// A curve that ends heading down, a straight segment back up from its end, and a curve that
    /// starts heading down again: both anchors are cusps, so the line through the tips starts again
    /// at each of them.
    #[test]
    fn the_comb_breaks_where_a_straight_segment_turns_back() {
        let a0 = Anchor { h_out: Point::new(0.0, -50.0), ..Anchor::corner(Point::new(0.0, 0.0)) };
        let a1 = Anchor { h_in: Point::new(100.0, -50.0), ..Anchor::corner(Point::new(100.0, 0.0)) };
        let a2 = Anchor { h_out: Point::new(100.0, -50.0), ..Anchor::corner(Point::new(100.0, -100.0)) };
        let a3 = Anchor { h_in: Point::new(200.0, -50.0), ..Anchor::corner(Point::new(200.0, -100.0)) };
        let sp = SubPath::new(vec![a0, a1, a2, a3], false);
        assert!(sp.segment_is_line(1));
        let teeth = curvature_comb(&sp, 3, 1000.0, MAX_COMB_TEETH);
        assert_eq!(teeth.len(), 9);
        assert_eq!(teeth.iter().map(|t| t.start).collect::<Vec<_>>(), [true, false, false, true, false, false, true, false, false]);
    }

    /// A closed comb closes at its first anchor when the curve goes on smoothly there, even with a
    /// cusp elsewhere, and stays open when the first anchor is the cusp.
    #[test]
    fn the_comb_closes_unless_its_first_anchor_is_a_cusp() {
        let closed = |h_in: Point| {
            let a0 = Anchor { h_in, h_out: Point::new(0.0, -50.0), ..Anchor::corner(Point::new(0.0, 0.0)) };
            let a1 = Anchor { h_in: Point::new(100.0, -50.0), h_out: Point::new(100.0, -25.0), ..Anchor::corner(Point::new(100.0, 0.0)) };
            let a2 = Anchor { h_in: Point::new(200.0, -25.0), h_out: Point::new(200.0, 50.0), ..Anchor::corner(Point::new(200.0, 0.0)) };
            SubPath::new(vec![a0, a1, a2], true)
        };
        let smooth = closed(Point::new(0.0, 50.0));
        let teeth = curvature_comb(&smooth, 3, 1000.0, MAX_COMB_TEETH);
        assert_eq!(teeth.iter().filter(|t| t.start).count(), 2, "the cusp at the second anchor breaks the comb");
        assert!(comb_closes(&smooth, &teeth));
        let cusp = closed(Point::new(0.0, -50.0));
        assert!(!comb_closes(&cusp, &curvature_comb(&cusp, 3, 1000.0, MAX_COMB_TEETH)));
        let circle = shapes::ellipse(Rect::new(0.0, 0.0, 100.0, 100.0));
        let sp = &circle.subpaths[0];
        assert!(comb_closes(sp, &curvature_comb(sp, 5, 1000.0, MAX_COMB_TEETH)));
    }

    /// A straight segment uses its chord at the seam even when a tiny handle points the other way.
    #[test]
    fn the_comb_stays_open_where_a_straight_segment_turns_back_at_the_seam() {
        let a0 = Anchor { h_in: Point::new(-1e-12, 0.0), h_out: Point::new(50.0, 0.0), ..Anchor::corner(Point::ORIGIN) };
        let a1 = Anchor { h_in: Point::new(100.0, 50.0), ..Anchor::corner(Point::new(100.0, 0.0)) };
        let mut sp = SubPath::new(vec![a0, a1], true);
        for line in [1, 0] {
            assert!(sp.segment_is_line(line));
            let teeth = curvature_comb(&sp, 3, 1000.0, MAX_COMB_TEETH);
            assert_eq!(teeth.len(), 6);
            assert!(teeth[0].at.distance(teeth[5].at) < 1e-9, "the teeth meet at the seam");
            assert!(!comb_closes(&sp, &teeth), "the chord reverses direction at the seam: {line}");
            sp.reverse();
            sp.anchors.rotate_right(1);
        }
    }

    /// A segment whose anchors sit on one point and whose handle is too short to count still has
    /// a direction at the seam, so a reversal there keeps the comb open.
    #[test]
    fn the_comb_stays_open_at_a_seam_segment_with_coincident_anchors() {
        let a0 = Anchor::corner(Point::ORIGIN);
        let a1 = Anchor::corner(Point::new(100.0, 0.0));
        let a2 = Anchor { h_out: Point::new(1e-12, 0.0), ..Anchor::corner(Point::ORIGIN) };
        let sp = SubPath::new(vec![a0, a1, a2], true);
        assert!(sp.segment_is_line(2));
        let teeth = curvature_comb(&sp, 3, 1000.0, MAX_COMB_TEETH);
        let (first, last) = (teeth.first().map(|t| t.at), teeth.last().map(|t| t.at));
        assert!(first.zip(last).is_some_and(|(f, l)| f.distance(l) < 1e-9), "the teeth meet at the seam: {teeth:?}");
        assert!(!comb_closes(&sp, &teeth), "the closing segment heads back against the first one");
    }

    /// Large finite line directions still break the comb at a reversal inside the path and at its seam.
    #[test]
    fn the_comb_breaks_where_large_straight_segments_turn_back() {
        let sp = SubPath::polyline(&[Point::ORIGIN, Point::new(1e155, 0.0), Point::ORIGIN], false);
        let teeth = curvature_comb(&sp, 2, 1.0, MAX_COMB_TEETH);
        assert_eq!(teeth.len(), 4);
        assert!(teeth.iter().all(|t| t.at.is_finite() && t.tip.is_finite()), "{teeth:?}");
        assert_eq!(teeth.iter().map(|t| t.start).collect::<Vec<_>>(), [true, false, true, false]);
        let closed = SubPath::polyline(&[Point::ORIGIN, Point::new(1e155, 0.0)], true);
        let teeth = curvature_comb(&closed, 2, 1.0, MAX_COMB_TEETH);
        assert_eq!(teeth.len(), 4);
        assert!(!comb_closes(&closed, &teeth), "the closing chord reverses direction at the first anchor");
    }

    /// A segment with no length and a handle drawn back onto its anchor do not panic and give no
    /// tooth where the curve has no direction; a scale that is not finite gives no comb.
    #[test]
    fn the_comb_skips_points_with_no_direction() {
        let p = Point::new(10.0, 10.0);
        assert!(curvature_comb(&SubPath::polyline(&[p, p], false), 4, 1000.0, MAX_COMB_TEETH).is_empty());
        let curve = SubPath::new(
            vec![Anchor { h_out: Point::new(50.0, 0.0), ..Anchor::corner(Point::new(0.0, 0.0)) }, Anchor::corner(Point::new(100.0, 100.0))],
            false,
        );
        let teeth = curvature_comb(&curve, 5, 1000.0, MAX_COMB_TEETH);
        assert_eq!(teeth.len(), 4, "the end whose handle sits on its anchor has no tooth: {teeth:?}");
        assert_eq!(teeth.iter().map(|t| t.start).collect::<Vec<_>>(), [true, false, false, false]);
        let back = SubPath::new(
            vec![Anchor::corner(Point::new(0.0, 0.0)), Anchor { h_in: Point::new(50.0, 0.0), ..Anchor::corner(Point::new(100.0, 100.0)) }],
            false,
        );
        let teeth = curvature_comb(&back, 5, 1000.0, MAX_COMB_TEETH);
        assert_eq!(teeth.len(), 4, "the start, whose handle sits on its anchor, has no tooth: {teeth:?}");
        assert!(teeth[0].start, "the comb starts after the point with no tooth");
        assert!(teeth.iter().all(|t| t.at.is_finite() && t.tip.is_finite()), "{teeth:?}");
        assert!(curvature_comb(&curve, 5, f64::NAN, MAX_COMB_TEETH).is_empty());
    }

    /// A cusp between samples starts a new line through the comb's tips after the cusp.
    #[test]
    fn the_comb_breaks_at_a_cusp_between_samples() {
        let bp = kurbo::BezPath::from_svg("M0 0 C100 100 0 100 100 0").unwrap();
        let sp = &crate::PathData::from_bezpath(&bp).subpaths[0];
        let teeth = curvature_comb(sp, 6, 1000.0, MAX_COMB_TEETH);
        assert_eq!(teeth.len(), 6, "the cusp falls between teeth");
        assert_eq!(teeth.iter().map(|t| t.start).collect::<Vec<_>>(), [true, false, false, true, false, false]);
        assert!(teeth.iter().all(|t| t.at.is_finite() && t.tip.is_finite()), "{teeth:?}");
    }

    /// With 2 teeth on a segment, as a large selection leaves it, a smooth arch whose ends head
    /// opposite ways keeps one line through its tips, and a cusp whose ends head 90° apart breaks it.
    #[test]
    fn the_comb_breaks_where_the_curve_stops_not_where_it_turns() {
        let comb = |svg: &str| {
            let bp = kurbo::BezPath::from_svg(svg).unwrap();
            curvature_comb(&crate::PathData::from_bezpath(&bp).subpaths[0], 2, 1000.0, MAX_COMB_TEETH)
        };
        let arch = comb("M0 0 C0 100 100 100 100 0");
        assert_eq!(arch.iter().map(|t| t.start).collect::<Vec<_>>(), [true, false], "a smooth arch: {arch:?}");
        let cusp = comb("M0 0 C100 100 0 100 100 0");
        assert_eq!(cusp.iter().map(|t| t.start).collect::<Vec<_>>(), [true, true], "a cusp: {cusp:?}");
        // Rounded off a cusp: the curve slows to a thousandth of its pace and still counts as stopping.
        let rounded = comb("M0 0 C100 100 0.05 100 100 0");
        assert_eq!(rounded.iter().map(|t| t.start).collect::<Vec<_>>(), [true, true], "a rounded cusp: {rounded:?}");
        // The middle of 3 teeth falls where a rounded cusp is slowest: no line reaches that tooth.
        let bp = kurbo::BezPath::from_svg("M0 0 C100 100 0.1 100 100.1 0").unwrap();
        let on = curvature_comb(&crate::PathData::from_bezpath(&bp).subpaths[0], 3, 1000.0, MAX_COMB_TEETH);
        assert_eq!(on.iter().map(|t| t.start).collect::<Vec<_>>(), [true, true, true], "a tooth on the rounded cusp: {on:?}");
    }

    /// Finite teeth keep both breaks at exact stops even when derivative dot products overflow.
    #[test]
    fn the_comb_keeps_stop_breaks_at_different_scales() {
        for size in [1.0, 1e155, 1e-100] {
            for direction in [Vec2::new(size, 0.0), Vec2::new(0.0, size)] {
                let sp = SubPath::new(
                    vec![
                        Anchor::with_handles(Point::ORIGIN, Point::ORIGIN, direction.to_point()),
                        Anchor::with_handles(Point::ORIGIN, (-direction).to_point(), Point::ORIGIN),
                    ],
                    false,
                );
                let teeth = curvature_comb(&sp, 4, 1.0, MAX_COMB_TEETH);
                assert_eq!(teeth.len(), 4, "size {size}");
                assert!(teeth.iter().all(|t| t.at.is_finite() && t.tip.is_finite()), "{teeth:?}");
                assert_eq!(teeth.iter().map(|t| t.start).collect::<Vec<_>>(), [true, true, false, true], "size {size}: {teeth:?}");
            }
        }
    }

    /// Stop classification and interval bounds survive overflow and underflow of unscaled dot products.
    #[test]
    fn stop_detection_is_independent_of_coordinate_scale() {
        for size in [1.0, 1e155, 1e-200] {
            let curve = |x| CubicBez::new((0.0, 0.0), (size, size), (x * size, size), (size, 0.0));
            for x in [0.0, 0.0005] {
                let cusp = curve(x);
                assert!(stops_between(cusp, 0.0, 1.0, polygon_length(cusp)), "cusp {x}, size {size}");
                assert!(!stops_between(cusp, 0.0, 0.25, polygon_length(cusp)), "stop outside interval, size {size}");
            }
            let arch = curve(0.5);
            assert!(!stops_between(arch, 0.0, 1.0, polygon_length(arch)), "rounded turn, size {size}");
        }
    }

    /// A stop is found when the speed polynomial is nearly of lower degree, and only inside the interval.
    #[test]
    fn stop_detection_handles_nearly_lower_degree_speed() {
        for nudge in [0.0, 1e-12, -1e-12, 1e-9] {
            let c = CubicBez::new((0.0, 0.0), (100.0, 100.0), (50.0, 50.0), (-150.0 + nudge, -150.0));
            let size = polygon_length(c);
            assert!(stops_between(c, 0.0, 1.0, size), "nudge {nudge}");
            assert!(stops_between(c, 0.3, 0.4, size), "nudge {nudge}");
            assert!(!stops_between(c, 0.0, 0.3, size), "nudge {nudge}: the stop is at t = 1/3");
            assert!(!stops_between(c, 0.4, 1.0, size), "nudge {nudge}: the stop is at t = 1/3");
            let sp = SubPath::new(vec![Anchor::with_handles(c.p0, c.p0, c.p1), Anchor::with_handles(c.p3, c.p2, c.p3)], false);
            let teeth = curvature_comb(&sp, 2, 1.0, MAX_COMB_TEETH);
            assert_eq!(teeth.iter().map(|t| t.start).collect::<Vec<_>>(), [true, true], "nudge {nudge}: {teeth:?}");
        }
    }

    /// A slow interval endpoint disconnects its tooth, in either traversal direction.
    #[test]
    fn the_comb_disconnects_near_stop_endpoints() {
        for reverse in [false, true] {
            let c = CubicBez::new((0.0, 0.0), (0.0003, 0.0), (50.0, 50.0), (100.0, 0.0));
            let c = if reverse { CubicBez::new(c.p3, c.p2, c.p1, c.p0) } else { c };
            let sp = SubPath::new(vec![Anchor::with_handles(c.p0, c.p0, c.p1), Anchor::with_handles(c.p3, c.p2, c.p3)], false);
            let teeth = curvature_comb(&sp, 2, 1.0, MAX_COMB_TEETH);
            assert_eq!(teeth.iter().map(|t| t.start).collect::<Vec<_>>(), [true, true], "reverse {reverse}: {teeth:?}");
            assert!(!stops_between(c, 0.25, 0.75, polygon_length(c)), "the fast interior stays connected");
        }
    }

    /// Near-stop teeth stay disconnected across an otherwise smooth segment join too.
    #[test]
    fn the_comb_disconnects_near_stops_at_segment_joins() {
        for (slow_in, slow_out) in [(true, false), (false, true), (false, false)] {
            let sp = SubPath::new(
                vec![
                    Anchor::with_handles(Point::new(-100.0, 0.0), Point::new(-100.0, 0.0), Point::new(-50.0, 50.0)),
                    Anchor::with_handles(
                        Point::ORIGIN,
                        Point::new(if slow_in { -0.0003 } else { -10.0 }, 0.0),
                        Point::new(if slow_out { 0.0003 } else { 10.0 }, 0.0),
                    ),
                    Anchor::with_handles(Point::new(100.0, 0.0), Point::new(50.0, 50.0), Point::new(100.0, 0.0)),
                ],
                false,
            );
            let teeth = curvature_comb(&sp, 2, 1.0, MAX_COMB_TEETH);
            assert_eq!(teeth.iter().map(|t| t.start).collect::<Vec<_>>(), [true, slow_in, slow_in || slow_out, slow_out], "{teeth:?}");
            let closed = SubPath::new(
                vec![
                    Anchor::with_handles(
                        Point::ORIGIN,
                        Point::new(if slow_in { -0.0003 } else { -10.0 }, 0.0),
                        Point::new(if slow_out { 0.0003 } else { 10.0 }, 0.0),
                    ),
                    Anchor::with_handles(Point::new(100.0, 0.0), Point::new(50.0, 50.0), Point::new(150.0, -50.0)),
                ],
                true,
            );
            let teeth = curvature_comb(&closed, 2, 1.0, MAX_COMB_TEETH);
            assert_eq!(comb_closes(&closed, &teeth), !slow_in && !slow_out, "a near-stop at the seam stays disconnected: {teeth:?}");
        }
    }

    /// A closed comb closes at its seam, and a cusp at the seam keeps it open, at any coordinate scale.
    #[test]
    fn the_comb_closes_at_tiny_and_huge_scales() {
        // Handles this small sit on their anchors, so tiny paths are made of straight segments.
        for s in [1.0, 1e-170, 1e-310, 1e155] {
            for back in [false, true] {
                let third = if back { Point::new(2.0 * s, 0.0) } else { Point::new(0.0, s) };
                let sp = SubPath::new(vec![Anchor::corner(Point::ORIGIN), Anchor::corner(Point::new(s, 0.0)), Anchor::corner(third)], true);
                let teeth = curvature_comb(&sp, 2, s, MAX_COMB_TEETH);
                assert_eq!(teeth.len(), 6, "size {s}, back {back}: {teeth:?}");
                assert_eq!(comb_closes(&sp, &teeth), !back, "size {s}, back {back}: {teeth:?}");
            }
        }
        for s in [1.0, 1e155] {
            for cusp in [false, true] {
                let back = if cusp { s } else { -s };
                let sp = SubPath::new(
                    vec![
                        Anchor::with_handles(Point::ORIGIN, Point::new(back, 0.0), Point::new(s, 0.0)),
                        Anchor::with_handles(Point::new(0.0, 2.0 * s), Point::new(s, 2.0 * s), Point::new(-s, 2.0 * s)),
                    ],
                    true,
                );
                let teeth = curvature_comb(&sp, 2, s, MAX_COMB_TEETH);
                assert_eq!(teeth.len(), 4, "size {s}, cusp {cusp}: {teeth:?}");
                assert_eq!(comb_closes(&sp, &teeth), !cusp, "size {s}, cusp {cusp}: {teeth:?}");
            }
        }
    }

    /// Directions at an anchor compare the same way at any coordinate scale.
    #[test]
    fn smooth_joins_are_independent_of_coordinate_scale() {
        let sp = SubPath::new(vec![Anchor::corner(Point::ORIGIN), Anchor::corner(Point::new(1.0, 0.0))], false);
        for s in [1.0, 1e-170, 1e-310, 1e155] {
            let ahead = Vec2::new(s, 0.0);
            assert!(smooth(&sp, 0, false, ahead, ahead), "straight on, size {s}");
            assert!(smooth(&sp, 0, false, ahead, Vec2::new(s, s * 1e-3)), "within the smooth turn, size {s}");
            assert!(!smooth(&sp, 0, false, ahead, Vec2::new(s, s * 0.1)), "a corner, size {s}");
            assert!(!smooth(&sp, 0, false, ahead, -ahead), "turning back, size {s}");
            assert!(!smooth(&sp, 0, false, ahead, Vec2::ZERO), "no direction, size {s}");
            assert_ne!(start_direction(CubicBez::new(Point::ORIGIN, Point::ORIGIN, Point::new(s, 0.0), Point::new(s, s))), Vec2::ZERO, "size {s}");
            assert_ne!(end_direction(CubicBez::new(Point::ORIGIN, Point::new(s, 0.0), Point::new(s, s), Point::new(s, s))), Vec2::ZERO, "size {s}");
        }
    }

    /// Scaling large coordinates and comb scale together preserves the first tooth's displacement.
    #[test]
    fn the_comb_preserves_curvature_at_extreme_scales() {
        let comb = |size: f64, scale: f64, bend: f64| {
            let sp = SubPath::new(
                vec![
                    Anchor::with_handles(Point::ORIGIN, Point::ORIGIN, Point::new(size, 0.0)),
                    Anchor::with_handles(Point::new(3.0 * size, 0.0), Point::new(2.0 * size, bend * size), Point::new(3.0 * size, 0.0)),
                ],
                false,
            );
            curvature_comb(&sp, 2, scale, MAX_COMB_TEETH)
        };
        for bend in [-1e-5, 0.0, 1e-5] {
            for factor in [-1e5, 0.0, 1e5] {
                let expected = comb(1.0, factor, bend)[0].tip;
                for size in [1e150, 1e155] {
                    let teeth = comb(size, size * factor, bend);
                    assert_eq!(teeth.len(), 2, "size {size}, bend {bend}, factor {factor}");
                    assert!(teeth.iter().all(|t| t.at.is_finite() && t.tip.is_finite()), "{teeth:?}");
                    assert!(teeth[0].tip.distance(expected) < 1e-12, "size {size}: {teeth:?}, expected {expected:?}");
                }
            }
        }
    }

    /// A tooth whose tip overflows is skipped, and the next finite tooth starts a new envelope.
    #[test]
    fn the_comb_breaks_after_a_nonfinite_tip() {
        let sp = SubPath::new(
            vec![
                Anchor::with_handles(Point::new(-1.0, 1.0), Point::new(-1.0, 1.0), Point::new(-1.0 / 3.0, -1.0 / 3.0)),
                Anchor::with_handles(Point::new(1.0, 1.0), Point::new(1.0 / 3.0, -1.0 / 3.0), Point::new(1.0, 1.0)),
            ],
            false,
        );
        let teeth = curvature_comb(&sp, 5, f64::MAX, MAX_COMB_TEETH);
        assert_eq!(teeth.len(), 4, "the middle tooth overflows");
        assert!(teeth.iter().all(|t| t.at.is_finite() && t.tip.is_finite()), "{teeth:?}");
        assert_eq!(teeth.iter().map(|t| t.start).collect::<Vec<_>>(), [true, false, true, false]);
        assert!(teeth[1].at.x < 0.0 && teeth[2].at.x > 0.0, "the gap is inside the segment");
    }

    /// A speed whose cube underflows still gives a finite tooth with the expected curvature.
    #[test]
    fn the_comb_preserves_a_tip_when_speed_cubed_underflows() {
        let sp = SubPath::new(
            vec![
                Anchor::with_handles(Point::ORIGIN, Point::ORIGIN, Point::new(1e-109, 0.0)),
                Anchor::with_handles(Point::ORIGIN, Point::new(1e-101, 1e-101), Point::ORIGIN),
            ],
            false,
        );
        let teeth = curvature_comb(&sp, 5, 1.0, MAX_COMB_TEETH);
        assert_eq!(teeth.len(), 5, "every tooth has a finite tip");
        assert!(teeth.iter().all(|t| t.at.is_finite() && t.tip.is_finite()), "{teeth:?}");
        assert!(teeth[0].start && teeth[0].at == Point::ORIGIN, "the first tooth starts the comb");
        let expected = 6e-101 / 3e-109 / 3e-109;
        assert!((teeth[0].tip.y / -expected - 1.0).abs() < 1e-12, "{teeth:?}");
    }

    /// A subpath with more segments than the budget allows keeps to it, with teeth spread to its
    /// far end rather than stopping part way.
    #[test]
    fn the_comb_is_capped_and_spread() {
        let points: Vec<Point> = (0..30_001).map(|i| Point::new(i as f64, (i % 2) as f64)).collect();
        let sp = SubPath::polyline(&points, false);
        let teeth = curvature_comb(&sp, 16, 1.0, 1000);
        assert!(teeth.len() <= 1000 && teeth.len() >= 900, "{}", teeth.len());
        assert!(teeth.last().is_some_and(|t| t.at.x > 29_000.0), "{:?}", teeth.last());
        assert_eq!(teeth.iter().filter(|t| t.start).count() * 2, teeth.len(), "each sampled segment starts a new line through the tips");
        let few = curvature_comb(&sp, 16, 1.0, 100_000);
        assert_eq!(few.len(), 60_000, "too many for 16 on each, so 2 on each");
    }

    /// A capped comb that skips the last segment does not close, even when the last segment it
    /// samples ends on the first anchor: the line through the tips would cross the skipped loop.
    #[test]
    fn a_capped_comb_does_not_close_across_a_skipped_segment() {
        let sp = SubPath::new(
            vec![
                Anchor::with_handles(Point::new(0.0, 0.0), Point::new(-50.0, -50.0), Point::new(50.0, 50.0)),
                Anchor::with_handles(Point::new(100.0, 0.0), Point::new(80.0, 40.0), Point::new(120.0, 20.0)),
                Anchor::with_handles(Point::new(100.0, 100.0), Point::new(140.0, 80.0), Point::new(60.0, 140.0)),
                Anchor::with_handles(Point::new(0.0, 0.0), Point::new(30.0, 120.0), Point::new(-60.0, 60.0)),
            ],
            true,
        );
        let teeth = curvature_comb(&sp, 16, 1000.0, 4);
        let (first, last) = (&teeth[0], &teeth[teeth.len() - 1]);
        assert!(last.segment < 3, "the closing segment is skipped: {teeth:?}");
        assert!(first.at.distance(last.at) < 1e-9, "the last sampled tooth sits on the first anchor");
        assert!(!comb_closes(&sp, &teeth), "the comb does not close across the skipped last segment");
        assert!(comb_closes(&sp, &curvature_comb(&sp, 16, 1000.0, MAX_COMB_TEETH)), "the full comb closes");
        let mut anchors: Vec<Anchor> = sp.anchors.iter().copied().collect();
        anchors[0].h_in = anchors[0].p;
        anchors.insert(0, Anchor { h_in: Point::new(-50.0, -50.0), ..Anchor::corner(Point::new(0.0, 0.0)) });
        let seam = SubPath::new(anchors, true);
        let full = curvature_comb(&seam, 16, 1000.0, MAX_COMB_TEETH);
        assert_eq!(full.first().map(|t| t.segment), Some(1), "the segment of no length at the seam has no teeth");
        assert!(comb_closes(&seam, &full), "the comb closes across a segment of no length");
    }

    /// Every segment of a circle drawn by [`shapes::ellipse`] is the usual cubic of a quarter
    /// turn, and the circle at any point of it is the circle itself: radius 100, center (150, 150).
    #[test]
    fn the_curvature_circle_of_a_circle_is_the_circle() {
        let pd = shapes::ellipse(Rect::new(50.0, 50.0, 250.0, 250.0));
        let sp = &pd.subpaths[0];
        for seg in 0..sp.segment_count() {
            for t in [0.0, 0.3, 0.5, 1.0] {
                let got = curvature_circle(sp.segment(seg), t, false).unwrap();
                assert!(got.nominal, "{seg} {t}");
                assert!((got.radius - 100.0).abs() < 1e-9 && got.center.distance(Point::new(150.0, 150.0)) < 1e-9, "{seg} {t}: {got:?}");
                assert!((got.at.distance(got.center) - 100.0).abs() < 1e-9, "the circle touches on its own edge");
            }
        }
    }

    /// A quarter circle of radius 10,000 whose handles are 0.09% longer than the usual cubic's still
    /// counts as the arc, and its middle lies a few points off the arc's circle: on the convex side
    /// the circle still touches the segment at that point, one radius from its center.
    #[test]
    fn the_convex_circle_of_a_near_arc_touches_the_segment() {
        let r = 10_000.0;
        let k = 4.0 / 3.0 * (std::f64::consts::FRAC_PI_8).tan() * r * 1.0009;
        let c = CubicBez::new(Point::new(r, 0.0), Point::new(r, k), Point::new(k, r), Point::new(0.0, r));
        assert!(circular_arc(c).is_some());
        let at = c.eval(0.5);
        assert!((at.distance(Point::ORIGIN) - r).abs() > 1.0, "the middle lies off the arc's circle");
        let got = curvature_circle(c, 0.5, true).unwrap();
        assert!(got.nominal);
        assert_eq!(got.at, at);
        assert!((got.center.distance(at) - got.radius).abs() < 1e-6, "{got:?}");
        assert!(got.center.distance(Point::ORIGIN) > got.radius, "the center is on the side away from the arc's");
    }

    /// The cubic's own radius of curvature on a quarter circle's segment is about 2.2% larger than
    /// the circle's at its ends and 0.6% larger at its middle: the nominal radius is the circle's.
    #[test]
    fn a_circle_segment_bends_near_its_radius() {
        let pd = shapes::ellipse(Rect::new(-100.0, -100.0, 100.0, 100.0));
        let seg = pd.subpaths[0].segment(0);
        for t in [0.0, 0.5, 1.0] {
            let (center, r) = osculating(seg, t).unwrap();
            assert!((r - 100.0).abs() < 2.5 && center.distance(Point::ORIGIN) < 2.5, "{t}: {center:?} {r}");
        }
    }

    /// With `arcs` off, a quarter circle's segment gives the cubic's own curvature, which is smaller
    /// than the circle's at its ends: the circle is not nominal and is larger than the arc's.
    #[test]
    fn without_arcs_a_circle_segment_gives_its_own_curvature() {
        let pd = shapes::ellipse(Rect::new(-100.0, -100.0, 100.0, 100.0));
        let sp = &pd.subpaths[0];
        let arc = curvature_circle_on_with(sp, 0, 0.0, false, true).unwrap();
        let own = curvature_circle_on_with(sp, 0, 0.0, false, false).unwrap();
        assert!(arc.nominal && !own.nominal, "{arc:?} {own:?}");
        assert!(own.radius > arc.radius && own.center != arc.center, "{arc:?} {own:?}");
        assert_eq!(own.at, sp.segment(0).eval(0.0));
    }

    /// On the parabola y = x² / 200, the curvature at its vertex is 1/100: drawn as a cubic from
    /// (-100, 50) to (100, 50), the circle at the middle has radius 100 and center (0, 100), above
    /// the curve on the side it bends toward; Shift's other side puts the center at (0, -100).
    #[test]
    fn the_curvature_circle_at_a_parabola_vertex() {
        // The quadratic (-100, 50), (0, -50), (100, 50) raised to a cubic.
        let (p0, q, p3) = (Point::new(-100.0, 50.0), Point::new(0.0, -50.0), Point::new(100.0, 50.0));
        let c = CubicBez::new(p0, p0 + (q - p0) * (2.0 / 3.0), p3 + (q - p3) * (2.0 / 3.0), p3);
        assert_eq!(circular_arc(c), None);
        let got = curvature_circle(c, 0.5, false).unwrap();
        assert!(!got.nominal && got.at.distance(Point::ORIGIN) < 1e-9, "{got:?}");
        assert!((got.radius - 100.0).abs() < 1e-9 && got.center.distance(Point::new(0.0, 100.0)) < 1e-9, "{got:?}");
        let other = curvature_circle(c, 0.5, true).unwrap();
        assert!((other.radius - 100.0).abs() < 1e-9 && other.center.distance(Point::new(0.0, -100.0)) < 1e-9, "{other:?}");
    }

    /// A straight segment, with its handles on its line or on its anchors, and the
    /// turning point of an S curve have no curvature circle.
    #[test]
    fn a_straight_segment_has_no_circle() {
        let (a, b) = (Point::new(10.0, 20.0), Point::new(130.0, 70.0));
        let on_line = CubicBez::new(a, a.lerp(b, 0.3), a.lerp(b, 0.7), b);
        assert_eq!(curvature_circle(on_line, 0.4, false), Err(NoCircle::Straight));
        // A line's handles sit on its anchors: straight at its ends too.
        for t in [0.0, 0.5, 1.0] {
            assert_eq!(curvature_circle(CubicBez::new(a, a, b, b), t, false), Err(NoCircle::Straight), "{t}");
        }
        let s = CubicBez::new(Point::new(0.0, 0.0), Point::new(50.0, 50.0), Point::new(50.0, -50.0), Point::new(100.0, 0.0));
        assert_eq!(curvature_circle(s, 0.5, false), Err(NoCircle::Straight));
        assert!(curvature_circle(s, 0.25, false).is_ok());
    }

    /// A segment that bends by a billionth of a point over 300 points is straight: the limit grows
    /// with the segment's speed, so a fast segment needs a larger bend to count as curved. A bend
    /// a million times larger is curved.
    #[test]
    fn a_fast_segment_that_barely_bends_is_straight() {
        let nearly = |dy: f64| CubicBez::new(Point::new(0.0, 0.0), Point::new(100.0, dy), Point::new(200.0, 0.0), Point::new(300.0, 0.0));
        assert_eq!(curvature_circle_with(nearly(1e-9), 0.5, false, false), Err(NoCircle::Straight));
        assert_eq!(osculating(nearly(1e-9), 0.5), Err(NoCircle::Straight));
        assert!(curvature_circle_with(nearly(1e-3), 0.5, false, false).is_ok());
    }

    /// The ends of a 60° cubic at radii 100 and 105 from where their normals cross are not the
    /// cubic of a circular arc, even with handles of the right length for the mean radius; the
    /// same cubic with both ends at radius 100 is one.
    #[test]
    fn ends_at_different_radii_are_not_a_circular_arc() {
        let turn = 60f64.to_radians();
        let arc = |r3: f64, mean: f64| {
            let handle = 4.0 / 3.0 * (turn / 4.0).tan() * mean;
            let (p0, p3) = (Point::new(100.0, 0.0), Point::new(r3 * turn.cos(), r3 * turn.sin()));
            CubicBez::new(p0, p0 + Vec2::new(0.0, handle), p3 - Vec2::new(-turn.sin(), turn.cos()) * handle, p3)
        };
        assert_eq!(circular_arc(arc(105.0, 102.5)), None);
        let (center, radius) = circular_arc(arc(100.0, 100.0)).unwrap();
        assert!(center.distance(Point::ORIGIN) < 1e-9 && (radius - 100.0).abs() < 1e-9, "{center:?} {radius}");
    }

    /// A cusp, a handle drawn back onto its anchor at that end, a segment with no length, points
    /// that are not finite and a `t` outside 0 to 1 have no curvature circle.
    #[test]
    fn a_cusp_has_no_circle() {
        let cusp = CubicBez::new(Point::new(0.0, 0.0), Point::new(100.0, 100.0), Point::new(0.0, 100.0), Point::new(100.0, 0.0));
        assert_eq!(curvature_circle(cusp, 0.5, false), Err(NoCircle::Cusp));
        let p = Point::new(5.0, 5.0);
        let retracted = CubicBez::new(Point::new(0.0, 0.0), Point::new(0.0, 0.0), Point::new(60.0, 40.0), Point::new(100.0, 0.0));
        assert_eq!(curvature_circle(retracted, 0.0, false), Err(NoCircle::Cusp));
        assert_eq!(curvature_circle(CubicBez::new(p, p, p, p), 0.5, false), Err(NoCircle::Cusp));
        let far = CubicBez::new(Point::new(f64::NAN, 0.0), p, p, Point::new(9.0, 0.0));
        assert_eq!(curvature_circle(far, 0.5, false), Err(NoCircle::Cusp));
        for t in [-0.1, 1.5, f64::NAN] {
            assert_eq!(curvature_circle(cusp, t, false), Err(NoCircle::Cusp), "{t}");
        }
    }

    /// At an anchor where a curve meets a line at a corner, the path has no single direction, from
    /// either segment; at a smooth anchor of a circle, and at the open ends of a path, the circle is
    /// drawn. A segment the subpath lacks has none.
    #[test]
    fn a_corner_anchor_has_no_circle() {
        let bp = kurbo::BezPath::from_svg("M0 0 C50 -50 100 -50 150 0 L300 0").unwrap();
        let sp = &crate::PathData::from_bezpath(&bp).subpaths[0];
        assert_eq!(curvature_circle_on(sp, 0, 1.0, false), Err(NoCircle::Corner));
        assert_eq!(curvature_circle_on(sp, 1, 0.0, false), Err(NoCircle::Corner));
        assert_eq!(curvature_circle_on(sp, 1, 0.5, false), Err(NoCircle::Straight));
        assert!(curvature_circle_on(sp, 0, 0.0, false).is_ok() && curvature_circle_on(sp, 0, 0.5, false).is_ok());
        assert_eq!(curvature_circle_on(sp, 2, 0.5, false), Err(NoCircle::Cusp));
        let circle = &shapes::ellipse(Rect::new(0.0, 0.0, 100.0, 100.0)).subpaths[0];
        for seg in 0..4 {
            for t in [0.0, 1.0] {
                assert!(curvature_circle_on(circle, seg, t, false).is_ok_and(|c| c.nominal), "{seg} {t}");
            }
        }
        // A closed triangle of curves: the anchor where the last segment meets the first is a corner.
        let bp = kurbo::BezPath::from_svg("M0 0 C10 -10 90 -10 100 0 C110 10 60 90 50 100 C40 90 -10 30 0 0 Z").unwrap();
        let tri = &crate::PathData::from_bezpath(&bp).subpaths[0];
        assert!(tri.closed);
        assert_eq!(curvature_circle_on(tri, 0, 0.0, false), Err(NoCircle::Corner));
    }

    /// A closed subpath whose only segment with length loops back to its start meets itself at its
    /// point: a teardrop's tip is a corner, from both ends of the loop.
    #[test]
    fn a_loop_that_meets_itself_at_an_angle_has_no_circle_there() {
        let a = Point::new(0.0, 0.0);
        let tip = |out: Point, back: Point| SubPath::new(vec![Anchor::with_handles(a, a, out), Anchor::with_handles(a, back, a)], true);
        let drop = tip(Point::new(100.0, -100.0), Point::new(100.0, 100.0));
        assert_eq!(drop.segment_count(), 2);
        assert_eq!(curvature_circle_on(&drop, 0, 0.0, false), Err(NoCircle::Corner));
        assert_eq!(curvature_circle_on(&drop, 0, 1.0, false), Err(NoCircle::Corner));
        assert!(curvature_circle_on(&drop, 0, 0.5, false).is_ok());
    }

    /// A segment with no length between a curve and a line, or a closed subpath whose last anchor
    /// repeats its first, still leaves a corner there: the segments with no length are passed over.
    #[test]
    fn a_corner_behind_a_segment_with_no_length_has_no_circle() {
        let (a, b, c) = (Point::new(0.0, 0.0), Point::new(150.0, 0.0), Point::new(300.0, 0.0));
        let curve_in = Anchor::with_handles(b, Point::new(100.0, -50.0), b);
        let open = SubPath::new(vec![Anchor::with_handles(a, a, Point::new(50.0, -50.0)), curve_in, Anchor::corner(b), Anchor::corner(c)], false);
        assert_eq!(curvature_circle_on(&open, 0, 1.0, false), Err(NoCircle::Corner));
        assert_eq!(curvature_circle_on(&open, 2, 0.0, false), Err(NoCircle::Corner), "from the line's side too");
        assert_eq!(curvature_circle_on(&open, 2, 0.5, false), Err(NoCircle::Straight));
        // A closed triangle of curves drawn back to its first anchor before it closes.
        let tri = SubPath::new(
            vec![
                Anchor::with_handles(a, a, Point::new(10.0, -10.0)),
                Anchor::with_handles(Point::new(100.0, 0.0), Point::new(90.0, -10.0), Point::new(110.0, 10.0)),
                Anchor::with_handles(Point::new(50.0, 100.0), Point::new(60.0, 90.0), Point::new(40.0, 90.0)),
                Anchor::with_handles(a, Point::new(-10.0, 30.0), a),
            ],
            true,
        );
        assert_eq!(tri.segment_count(), 4);
        assert_eq!(curvature_circle_on(&tri, 0, 0.0, false), Err(NoCircle::Corner));
        assert_eq!(curvature_circle_on(&tri, 2, 1.0, false), Err(NoCircle::Corner));
    }

    /// An anchor whose handles turn by a thousandth of a radian, as rounded coordinates leave them,
    /// is smooth; one marked smooth is smooth unless its handles turn by 90° or more; a turn of 2°
    /// is a corner.
    #[test]
    fn a_nearly_smooth_or_marked_smooth_anchor_has_a_circle() {
        let mid = |out_x: f64, kind: AnchorKind| {
            let p = Point::new(100.0, 0.0);
            let mut an = Anchor::with_handles(p, Point::new(100.0, -50.0), Point::new(out_x, 50.0));
            an.kind = kind;
            let ends = |q: Point, h: Point| Anchor::with_handles(q, h, h);
            SubPath::new(vec![ends(Point::new(0.0, 0.0), Point::new(0.0, -50.0)), an, ends(Point::new(0.0, 100.0), Point::new(0.0, 150.0))], false)
        };
        let rounded = mid(100.05, AnchorKind::Corner);
        assert!(curvature_circle_on(&rounded, 0, 1.0, false).is_ok() && curvature_circle_on(&rounded, 1, 0.0, false).is_ok());
        let turned = 50.0 * 2f64.to_radians().tan();
        assert_eq!(curvature_circle_on(&mid(100.0 - turned, AnchorKind::Corner), 0, 1.0, false), Err(NoCircle::Corner));
        assert!(curvature_circle_on(&mid(100.0 - turned, AnchorKind::Smooth), 0, 1.0, false).is_ok());
        // Marked smooth, with the out handle pointing back along the in handle.
        let mut back = mid(100.0, AnchorKind::Smooth);
        back.anchors.get_mut(1).unwrap().h_out = Point::new(100.0, -40.0);
        assert_eq!(curvature_circle_on(&back, 0, 1.0, false), Err(NoCircle::Corner));
        assert_eq!(curvature_circle_on(&back, 1, 0.0, false), Err(NoCircle::Corner));
        // Marked smooth, with the out handle square to the in handle: a turn of 90°.
        let mut square = mid(100.0, AnchorKind::Smooth);
        square.anchors.get_mut(1).unwrap().h_out = Point::new(150.0, 0.0);
        assert_eq!(curvature_circle_on(&square, 0, 1.0, false), Err(NoCircle::Corner));
    }

    /// An arc's cubic is taken only up to a quarter turn, with both ends on one circle and handles
    /// of the arc's length: a third of a circle, a circle squashed into an ellipse and handles 1%
    /// too long give the cubic's own curvature.
    #[test]
    fn only_a_true_arc_of_a_quarter_turn_or_less_is_nominal() {
        let arc = |deg: f64, r: f64, stretch: f64, handle: f64| {
            let th = deg.to_radians();
            let k = 4.0 / 3.0 * (th / 4.0).tan() * r * handle;
            let (p0, p3) = (Point::new(r, 0.0), Point::new(r * th.cos() * stretch, r * th.sin()));
            CubicBez::new(p0, p0 + Vec2::new(0.0, k), p3 + Vec2::new(th.sin(), -th.cos()) * k, p3)
        };
        let (center, r) = circular_arc(arc(60.0, 50.0, 1.0, 1.0)).unwrap();
        assert!(center.distance(Point::ORIGIN) < 1e-9 && (r - 50.0).abs() < 1e-9);
        assert!(circular_arc(arc(90.0, 50.0, 1.0, 1.0)).is_some());
        assert_eq!(circular_arc(arc(120.0, 50.0, 1.0, 1.0)), None);
        assert_eq!(circular_arc(arc(60.0, 50.0, 1.1, 1.0)), None);
        assert_eq!(circular_arc(arc(60.0, 50.0, 1.0, 1.01)), None);
        // On the convex side, the circle touches the arc's circle from outside.
        let c = curvature_circle(arc(60.0, 50.0, 1.0, 1.0), 0.0, true).unwrap();
        assert!(c.nominal && c.center.distance(Point::new(100.0, 0.0)) < 1e-9 && (c.radius - 50.0).abs() < 1e-9, "{c:?}");
    }
}
