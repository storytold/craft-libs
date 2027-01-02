//! Lengthen an open path at one end, carrying on the way it runs there, or shorten it back along
//! itself: [`extend_open`], and [`extend_length_to`] for the length that brings the end nearest a
//! point (what a drag asks for).

use std::f64::consts::{FRAC_PI_2, PI};

use craft_geom::{Anchor, AnchorKind, SubPath};
use kurbo::{CubicBez, ParamCurve, ParamCurveArclen, ParamCurveDeriv, Point, Vec2};

use super::{ACCURACY, SAME_LENGTH, TINY, nearest_on};
use crate::fit::end_tangent;

/// How an end carries on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtendMode {
    /// In a straight line along the end's direction.
    Straight,
    /// By stretching the last segment's curve on past its end (no anchor added).
    Bezier,
    /// Along the circle that matches the end's curvature, at most half way round.
    Arc,
}

impl ExtendMode {
    pub const ALL: [Self; 3] = [Self::Straight, Self::Bezier, Self::Arc];

    pub fn id(self) -> &'static str {
        match self {
            Self::Straight => "straight",
            Self::Bezier => "bezier",
            Self::Arc => "arc",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id() == s)
    }
}

/// The least length (pt) shortening leaves of a path.
const MIN_LEFT: f64 = 1e-3;
/// An end straighter than this radius (pt) carries on in a straight line in [`ExtendMode::Arc`].
const MAX_RADIUS: f64 = 1e6;
/// The farthest (in its parameter) [`ExtendMode::Bezier`] stretches a segment.
const MAX_STRETCH: f64 = 1024.0;

pub(super) fn finite(sp: &SubPath) -> bool {
    let ok = |p: Point| p.x.is_finite() && p.y.is_finite();
    sp.anchors.iter().all(|a| ok(a.p) && ok(a.h_in) && ok(a.h_out))
}

fn length(sp: &SubPath) -> f64 {
    (0..sp.segment_count()).map(|s| sp.segment(s).arclen(ACCURACY)).sum()
}

/// The last segment of an open subpath of two anchors or more.
fn last_segment(sp: &SubPath) -> Option<CubicBez> {
    let n = sp.segment_count();
    (n > 0).then(|| sp.segment(n - 1))
}

/// Open subpath `sp` (two anchors or more) lengthened by `length` pt at its first (`at_start`) or
/// last anchor the way `mode` says, or shortened along itself by a negative `length`. `None` when it
/// is closed, too short, not finite, or shortening would leave nothing of it.
pub fn extend_open(sp: &SubPath, at_start: bool, length: f64, mode: ExtendMode) -> Option<SubPath> {
    if !valid_extension(sp, length) {
        return None;
    }
    let mut s = sp.clone();
    if at_start {
        s.reverse();
    }
    let mut out = extend_end(s, length, mode)?;
    if at_start {
        out.reverse();
    }
    Some(out)
}

fn valid_extension(sp: &SubPath, length: f64) -> bool {
    !sp.closed && sp.anchors.len() >= 2 && length.is_finite() && finite(sp)
}

/// Extend the last anchor of an already validated and oriented working subpath.
fn extend_end(s: SubPath, length: f64, mode: ExtendMode) -> Option<SubPath> {
    match mode {
        _ if length < 0.0 => trim_end(s, -length),
        _ if length == 0.0 => Some(s),
        ExtendMode::Straight => straight_end(s, length),
        ExtendMode::Bezier => bezier_end(s, length),
        ExtendMode::Arc => arc_end(s, length),
    }
}

/// The length (pt) [`extend_open`] takes to bring the end of `sp` nearest `to`: positive along the
/// way `mode` carries the end on, negative back along the path (never all of it). When a place on
/// the path is as near as the nearest one on the extension, or `to` lies on the path within a
/// ten-thousandth of a point, the end goes back to it. The length is
/// 0 when the end is less than a ten-thousandth of a point away from its place. `None` when there is
/// no such end.
pub fn extend_length_to(sp: &SubPath, at_start: bool, to: Point, mode: ExtendMode) -> Option<f64> {
    if !(to.x.is_finite() && to.y.is_finite()) {
        return None;
    }
    let mut s = sp.clone();
    if at_start {
        s.reverse();
    }
    let total = length(&s);
    let end = s.anchors.last()?.p;
    // Long enough to reach past the pointer; the original stays a prefix of the result.
    let probe = (to.distance(end) * 2.0).max(1.0);
    if !valid_extension(&s, probe) {
        return None;
    }
    // An arc is measured on its circle, so only the path itself is searched.
    let arc = if mode == ExtendMode::Arc { arc_to(&last_segment(&s)?, to) } else { None };
    let ext = if arc.is_some() { s } else { extend_end(s, probe, mode)? };
    let (seg, t, off) = nearest_on(&ext, to)?;
    let change = match arc {
        // The path itself is the place of a point on it, although the distance measured there is not exactly 0.
        Some((len, left)) if left < off && off > SAME_LENGTH => len,
        _ => {
            let before: f64 = (0..seg).map(|k| ext.segment(k).arclen(ACCURACY)).sum();
            let along = before + ext.segment(seg).subsegment(0.0..t).arclen(ACCURACY);
            (along - total).max(MIN_LEFT - total)
        }
    };
    Some(if change.abs() < SAME_LENGTH { 0.0 } else { change })
}

/// `s` with `cut` pt taken off its end.
fn trim_end(mut s: SubPath, cut: f64) -> Option<SubPath> {
    if cut > length(&s) - MIN_LEFT {
        return None;
    }
    let mut left = cut;
    #[expect(clippy::while_float, reason = "each turn but the last takes an anchor off `s`")]
    while left > 0.0 {
        let c = last_segment(&s)?;
        let len = c.arclen(ACCURACY);
        if left >= len {
            s.anchors.pop();
            left -= len;
            if let Some(a) = s.anchors.last_mut() {
                a.h_out = a.p;
                a.kind = AnchorKind::Corner;
            }
            continue;
        }
        let t = super::inv_arclen(&c, len - left, len);
        let seg = s.segment_count() - 1;
        if s.segment_is_line(seg) {
            let p = s.segment_point(seg, t);
            *s.anchors.last_mut()? = Anchor::corner(p);
        } else {
            let part = c.subsegment(0.0..closer_cut(&c, len - left, t));
            s.anchors[seg].h_out = part.p1;
            *s.anchors.last_mut()? = Anchor { p: part.p3, h_in: part.p2, h_out: part.p3, kind: AnchorKind::Corner };
        }
        break;
    }
    (s.anchors.len() >= 2).then_some(s)
}

/// The parameter at distance `want` along `c`, one step nearer to it than `t`, which is about there.
/// It is `t` when the step would leave the curve or end no nearer to `want`, as it can beside a cusp.
/// The direction of the end depends on the place of the cut, and with it how near a straight line
/// from there passes a far point.
pub(super) fn closer_cut(c: &CubicBez, want: f64, t: f64) -> f64 {
    let rest = |t: f64| want - c.subsegment(0.0..t).arclen(ACCURACY);
    let next = t + rest(t) / c.deriv().eval(t).to_vec2().hypot();
    if (0.0..=1.0).contains(&next) && rest(next).abs() < rest(t).abs() { next } else { t }
}

/// `sp` with a straight segment `len` pt long added at its end, along its end's direction.
fn straight_end(mut s: SubPath, len: f64) -> Option<SubPath> {
    let dir = end_tangent(&last_segment(&s)?);
    let a = s.anchors.last_mut()?;
    a.h_out = a.p;
    let p = a.p + dir * len;
    s.anchors.push(Anchor::corner(p));
    Some(s)
}

/// `sp` with its last segment's curve stretched on by `len` pt (its end anchor moved, no anchor
/// added); a straight last segment just grows.
fn bezier_end(mut s: SubPath, len: f64) -> Option<SubPath> {
    let c = last_segment(&s)?;
    let k = s.anchors.len();
    if s.segment_is_line(k - 2) {
        let p = c.p3 + end_tangent(&c) * len;
        *s.anchors.last_mut()? = Anchor::corner(p);
        return Some(s);
    }
    let target = c.arclen(ACCURACY) + len;
    let reach = |t: f64| c.subsegment(0.0..t).arclen(ACCURACY);
    let mut hi = 2.0;
    while reach(hi) < target && hi < MAX_STRETCH {
        hi *= 2.0;
    }
    let mut lo = 1.0;
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if reach(mid) < target { lo = mid } else { hi = mid }
    }
    let ext = c.subsegment(0.0..hi);
    s.anchors.get_mut(k - 2)?.h_out = ext.p1;
    *s.anchors.last_mut()? = Anchor { p: ext.p3, h_in: ext.p2, h_out: ext.p3, kind: AnchorKind::Corner };
    Some(s)
}

/// The signed radius of the circle through three points (positive when the turn from `a` through
/// `b` to `c` is counter-clockwise in the x→y sense); `None` when they lie in a line.
fn signed_radius(a: Point, b: Point, c: Point) -> Option<f64> {
    let cross = (b - a).cross(c - b);
    let r = (b - a).hypot() * (c - b).hypot() * (c - a).hypot() / (2.0 * cross.abs());
    (cross.abs() > TINY && r.is_finite()).then(|| r.copysign(cross))
}

/// `v` turned by `a` radians (x toward y).
fn rot(v: Vec2, a: f64) -> Vec2 {
    let (s, c) = a.sin_cos();
    Vec2::new(v.x * c - v.y * s, v.x * s + v.y * c)
}

/// The circle that leaves the end of `c` in its direction with the curvature it ends with: its
/// center and its [`signed_radius`]. `None` where `c` ends straight.
fn end_circle(c: &CubicBez) -> Option<(Point, f64)> {
    let r = signed_radius(c.eval(0.96), c.eval(0.98), c.p3).filter(|r| r.abs() <= MAX_RADIUS)?;
    let dir = end_tangent(c);
    Some((c.p3 + Vec2::new(-dir.y, dir.x) * r, r))
}

/// The length (pt) of the arc from the end of `c` along its circle, at most half way round, to the
/// place nearest `to`, and the distance from there to `to`. `None` where `c` ends straight.
fn arc_to(c: &CubicBez, to: Point) -> Option<(f64, f64)> {
    let (center, r) = end_circle(c)?;
    let (from, aim) = (c.p3 - center, to - center);
    // How far round the circle `to` lies, in the direction of the arc.
    let turn = (from.cross(aim) * r.signum()).atan2(from.dot(aim));
    // Beside the other half of the circle, the nearer of the arc's two ends is the place.
    let turn = if turn < -FRAC_PI_2 { PI } else { turn.max(0.0) };
    Some((turn * r.abs(), to.distance(center + rot(from, turn.copysign(r)))))
}

/// `sp` carried on by an arc `len` pt long (at most half a circle) of its end's circle
/// ([`end_circle`]); straight where it ends straight.
fn arc_end(mut s: SubPath, len: f64) -> Option<SubPath> {
    let c = last_segment(&s)?;
    let Some((centre, r)) = end_circle(&c) else { return straight_end(s, len) };
    let (p, dir, radius) = (c.p3, end_tangent(&c), r.abs());
    let turn = (len / radius).min(PI).copysign(r);
    let pieces = (turn.abs() / FRAC_PI_2).ceil().max(1.0) as usize;
    let step = turn / pieces as f64;
    let h = 4.0 / 3.0 * (step.abs() / 4.0).tan() * radius;
    let at = |phi: f64| (centre + rot(p - centre, phi), rot(dir, phi));
    let first = at(0.0);
    let end = s.anchors.last_mut()?;
    end.h_out = first.0 + first.1 * h;
    if end.has_in() {
        end.kind = AnchorKind::Smooth;
    }
    for j in 1..=pieces {
        let (q, t) = at(step * j as f64);
        let h_out = if j < pieces { q + t * h } else { q };
        let kind = if j < pieces { AnchorKind::Smooth } else { AnchorKind::Corner };
        s.anchors.push(Anchor { p: q, h_in: q - t * h, h_out, kind });
    }
    Some(s)
}
