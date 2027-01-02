//! Sliding an anchor along its path: the anchor moves to a point on one of its two segments and
//! the segments beside it are refitted, so the outline stays where it was. It is a new anchor at
//! that point (an exact split) with the old one removed by the shared keep-shape refit.

use craft_geom::SubPath;
use kurbo::common::solve_quadratic;
use kurbo::{CubicBez, ParamCurveNearest, Point, Vec2};

use super::crossings::at_end;
use super::{ACCURACY, TINY, insert_at, neighbours};
use crate::addons::keep_shape::remove_anchor_keep_shape;
use crate::fit::is_straight;

/// How far along a neighbouring segment an anchor can slide: stopping short of the next anchor
/// keeps a segment between them.
pub const MAX_SLIDE: f64 = 0.98;

/// What rounding leaves of a tangent vector that is 0, as a part of the longest one of the three that give the
/// curve's tangents.
const TANGENT_ROUNDING: f64 = 128.0 * f64::EPSILON;
/// The tangent at an end of a segment is at a snapping angle when the sine of four times its angle from the base
/// is within this of 0, which is what rounding leaves. Where the tangent turns back, this is compared with the
/// distance of its tip from the line at the snapping angle, as a part of its length.
const END_TURN: f64 = 1e-13;
/// How far from an end of a segment, as a parameter, a place can be found for the end itself.
const END_REACH: f64 = 1e-6;

/// The indices of the anchors beside anchor `i`; `None` for an end of an open subpath.
fn both_neighbours(sp: &SubPath, i: usize) -> Option<(usize, usize)> {
    if i >= sp.anchors.len() {
        return None;
    }
    match neighbours(sp, i) {
        (Some(prev), Some(next)) => Some((prev, next)),
        _ => None,
    }
}

/// Anchor `index` of `sp` moved along the path by `t` → (the new subpath, how far its outline
/// strays from the old one, in points). `t` says where: a positive one is the curve parameter on
/// the segment after the anchor, a negative one the parameter back from the end of the segment
/// before it (`-t` from 1). The subpath keeps its anchor count and the anchor its index. `None` when the anchor can't slide: an end of
/// an open subpath, out of range, `t` not a number or past [`MAX_SLIDE`], non-finite coordinates,
/// or a closed subpath of two anchors.
pub fn slide_anchor(sp: &SubPath, index: usize, t: f64) -> Option<(SubPath, f64)> {
    if t.is_nan() || t.abs() > MAX_SLIDE {
        return None;
    }
    let (prev, _) = both_neighbours(sp, index)?;
    let forward = t > 0.0;
    let (split, _) = if forward { insert_at(sp, &[(index, t)]) } else { insert_at(sp, &[(prev, 1.0 + t)]) };
    // Too small a move to split a segment: the anchor stays.
    if split.anchors.len() == sp.anchors.len() {
        return Some((sp.clone(), 0.0));
    }
    // Backward the new anchor comes just before the old one, or last on a closed subpath's first.
    let old = if !forward && index > 0 { index + 1 } else { index };
    let (mut out, strayed) = remove_anchor_keep_shape(&split, old)?;
    if !forward && index == 0 {
        out.anchors.rotate_right(1);
    }
    Some((out, strayed))
}

/// The slide (see [`slide_anchor`]) that brings anchor `index` nearest to `p`, held to
/// [`MAX_SLIDE`]; `None` when the anchor can't slide.
pub fn slide_t_at(sp: &SubPath, index: usize, p: Point) -> Option<f64> {
    let (prev, _) = both_neighbours(sp, index)?;
    let (before, after) = (sp.segment(prev).nearest(p, ACCURACY), sp.segment(index).nearest(p, ACCURACY));
    let t = if before.distance_sq < after.distance_sq { before.t - 1.0 } else { after.t };
    Some(t.clamp(-MAX_SLIDE, MAX_SLIDE))
}

/// The slides of anchor `index` (see [`slide_anchor`]) that land where the path's tangent is at a
/// multiple of 45° from `base` degrees, in order.
pub fn slide_stops(sp: &SubPath, index: usize, base: f64) -> Vec<f64> {
    let Some((prev, _)) = both_neighbours(sp, index) else { return vec![] };
    let (before, after) = (sp.segment(prev), sp.segment(index));
    // A stop that is one place with the anchor is no slide, as in `insert_at`.
    let back = tangent_stops(&before, base).into_iter().filter(|&t| at_end(&before, t) < 1.0).map(|t| t - 1.0);
    let forward = tangent_stops(&after, base).into_iter().filter(|&t| at_end(&after, t) > 0.0);
    back.chain(forward).filter(|t| t.abs() <= MAX_SLIDE).collect()
}

/// The parameters of `c` inside 0..1 where its tangent is at a multiple of 45° from `base`
/// degrees, in order. A straight segment has none: its tangent never reaches one or never leaves.
/// A place where the curve has no tangent, as at the tip of a cusp, is none either.
fn tangent_stops(c: &CubicBez, base: f64) -> Vec<f64> {
    if is_straight(c, TINY) {
        return vec![];
    }
    // The tangent vectors are a quadratic curve with these control points, here turned so that `base` is level.
    let (sin, cos) = (base % 45.0).to_radians().sin_cos();
    let hull = [c.p1 - c.p0, c.p2 - c.p1, c.p3 - c.p2].map(|v| Vec2::new(v.x * cos + v.y * sin, v.y * cos - v.x * sin));
    let slack = hull.iter().fold(0.0, |longest: f64, v| longest.max(v.hypot())) * TANGENT_ROUNDING;
    // Each is 0 for a vector at two opposite multiples of 45°.
    let off_multiple: [fn(Vec2) -> f64; 4] = [|v| v.y, |v| v.x, |v| v.x - v.y, |v| v.x + v.y];
    let zeros = off_multiple.into_iter().flat_map(|off| places_at(&hull, off, slack));
    let mut out: Vec<f64> = zeros.filter(|&t| t > 0.0 && t < 1.0 && vector_at(&hull, t).hypot() > slack).collect();
    out.sort_by(f64::total_cmp);
    // Rounding can put a place beside an end of `c` whose own tangent is at a multiple.
    let at_multiple = |v: Vec2| v.hypot() > slack && (v.y.atan2(v.x) * 4.0).sin().abs() <= END_TURN;
    let [first, _, last] = hull;
    let (start, end) = (at_multiple(first), at_multiple(last));
    out.retain(|&t| !(start && t <= END_REACH) && !(end && t >= 1.0 - END_REACH));
    out
}

/// The vector at the parameter `t` of the quadratic Bézier curve with the control points `hull`.
fn vector_at(&[first, middle, last]: &[Vec2; 3], t: f64) -> Vec2 {
    let s = 1.0 - t;
    first * (s * s) + middle * (2.0 * s * t) + last * (t * t)
}

/// The parameters at which `off`, a linear function of a vector, is 0 on the quadratic Bézier curve with the control
/// points `hull`. A length within `slack` of 0 is what rounding leaves of 0. Some parameters can lie outside 0..1.
fn places_at(hull: &[Vec2; 3], off: fn(Vec2) -> f64, slack: f64) -> Vec<f64> {
    let [a, b, c] = hull.map(off);
    let bend = a - 2.0 * b + c;
    let zeros: Vec<f64> = solve_quadratic(a, 2.0 * (b - a), bend).into_iter().collect();
    // Where `off` stops growing or falling. It is no number, or far outside, when `off` changes evenly.
    let turn = (a - b) / bend;
    if !(-END_REACH..=1.0 + END_REACH).contains(&turn) {
        return zeros;
    }
    let (least, length) = ((a + (b - a) * turn).abs(), vector_at(hull, turn).hypot());
    let touches = least <= length * END_TURN;
    // Rounding can make two zeros of one, or none.
    let one = least <= slack && (touches || length <= slack);
    if one || (touches && zeros.is_empty()) { vec![turn] } else { zeros }
}
