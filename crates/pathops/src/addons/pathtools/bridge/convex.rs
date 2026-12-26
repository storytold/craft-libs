//! The center of a bridging arc lies on both outward offsets at the requested radius.
//! On a smooth convex curve the offset runs forward with the same tangent, so between
//! consecutive x or y extrema of the cubic, its offset too stays in the box of its ends.
//! Bisect only overlapping boxes, keeping parameters on the original cubics throughout.

use craft_geom::{AnchorKind, PathData, SubPath};
use kurbo::{CubicBez, ParamCurve, ParamCurveDeriv, ParamCurveExtrema, Point, Rect, Vec2};

use super::super::{Outline, common_tangents, slice};
use super::{BridgeError, arc, circle_of, closed, smooth_bridge};
use crate::fit::{end_tangent, start_tangent, unit};

/// Join two single, smooth, closed convex paths by two concave arcs of `radius` pt. Two
/// circles use [`smooth_bridge`]. Otherwise the stretches outside the contacts retain their
/// original Bézier curves, in either input winding. Sharp corners, ambiguous contacts and
/// searches exceeding 65,536 pairs of offset pieces return [`BridgeError::Bad`].
pub fn smooth_bridge_paths(a: &PathData, b: &PathData, radius: f64) -> Result<SubPath, BridgeError> {
    if !radius.is_finite() || radius <= 0.0 {
        return Err(BridgeError::Bad);
    }
    // circle_of tolerates small radial errors, even the flat edges of a many-sided polygon.
    let (first, oa) = convex(a)?;
    let (second, ob) = convex(b)?;
    if let (Some(a), Some(b)) = (circle_of(a), circle_of(b)) {
        return smooth_bridge(a, b, radius);
    }
    let (a, b) = (first, second);
    let scale = oa.size().max(ob.size()).max(radius);
    // Resolve the arc direction even for a small radius on a large outline, down to
    // the precision available at the drawing's coordinates.
    let magnitude = scale.max(oa.center().to_vec2().hypot()).max(ob.center().to_vec2().hypot());
    let tol = (1e-12 * scale).min(1e-10 * radius).max(f64::EPSILON * magnitude);
    if radius <= tol || oa.size().min(ob.size()) <= tol {
        return Err(BridgeError::Bad);
    }
    if common_tangents(&oa, &ob).map_err(|_| BridgeError::Inside)?.is_empty() {
        return Err(BridgeError::Inside);
    }
    let [ab, ba] = contacts(&a, &b, radius, tol)?;
    let mut segs = vec![];
    outside(&mut segs, &a, ba.a, ab.a);
    bridge(&mut segs, ab, ba, radius, tol)?;
    outside(&mut segs, &b, ab.b, ba.b);
    bridge(&mut segs, ba, ab, radius, tol)?;
    closed(&segs, AnchorKind::Smooth)
}

fn convex(path: &PathData) -> Result<(SubPath, Outline), BridgeError> {
    let [sp] = path.subpaths.as_slice() else { return Err(BridgeError::Bad) };
    let outline = Outline::convex(sp).map_err(|_| BridgeError::Bad)?;
    let mut sp = sp.clone();
    if matches!(outline, Outline::Convex { ccw: false, .. }) {
        sp.reverse();
    }
    // At a corner the offset includes an extra circular arc with no unique path tangent.
    for i in 0..sp.segment_count() {
        let c = sp.segment(i);
        if c.p0 == c.p3 || (end_tangent(&c) - start_tangent(&sp.segment(i + 1))).hypot() > 1e-8 {
            return Err(BridgeError::Bad);
        }
    }
    Ok((sp, outline))
}

/// One monotone stretch of an offset, indexed by its source segment and parameter.
#[derive(Clone, Copy)]
struct Piece {
    i: usize,
    lo: f64,
    hi: f64,
}

impl Piece {
    fn split(self) -> [Self; 2] {
        let mid = (self.lo + self.hi) / 2.0;
        [Self { hi: mid, ..self }, Self { lo: mid, ..self }]
    }

    fn bounds(self, sp: &SubPath, r: f64) -> Result<Rect, BridgeError> {
        let c = sp.segment(self.i);
        let at = |t: f64| {
            let d = if t == 0.0 {
                start_tangent(&c)
            } else if t == 1.0 {
                end_tangent(&c)
            } else {
                unit(c.deriv().eval(t).to_vec2()).ok_or(BridgeError::Bad)?
            };
            let p = c.eval(t) + Vec2::new(d.y, -d.x) * r;
            p.is_finite().then_some(p).ok_or(BridgeError::Bad)
        };
        Ok(Rect::from_points(at(self.lo)?, at(self.hi)?))
    }

    fn contact(self, sp: &SubPath) -> (f64, Point) {
        // Both neighboring pieces can reach the same anchor. Avoid leaving a sliver
        // of a cubic between that anchor and the computed contact.
        let t = (self.lo + self.hi) / 2.0;
        let t = if (t - t.round()).abs() < 1e-11 { t.round() } else { t };
        (self.i as f64 + t, sp.segment(self.i).eval(t))
    }
}

fn pieces(sp: &SubPath) -> Vec<Piece> {
    let mut pieces = vec![];
    for i in 0..sp.segment_count() {
        let mut lo = 0.0;
        for hi in sp.segment(i).extrema().into_iter().chain([1.0]) {
            if hi > lo {
                pieces.push(Piece { i, lo, hi });
                lo = hi;
            }
        }
    }
    pieces
}

#[derive(Clone, Copy)]
struct Contact {
    center: Point,
    a: f64,
    b: f64,
    from: Point,
    to: Point,
}

fn contacts(a: &SubPath, b: &SubPath, r: f64, tol: f64) -> Result<[Contact; 2], BridgeError> {
    let mut found: [Option<Contact>; 2] = [None, None];
    let mut budget = 65_536usize;
    let mut stack = vec![];
    let second = pieces(b);
    for x in pieces(a) {
        for &y in &second {
            stack.push((x, y));
            while let Some((x, y)) = stack.pop() {
                budget = budget.checked_sub(1).ok_or(BridgeError::Bad)?;
                let (u, v) = (x.bounds(a, r)?, y.bounds(b, r)?);
                if !u.inflate(tol, tol).overlaps(v) {
                    continue;
                }
                let size = |bounds: Rect| bounds.width().max(bounds.height());
                if size(u).max(size(v)) > tol {
                    if size(u) >= size(v) {
                        stack.extend(x.split().map(|half| (half, y)));
                    } else {
                        stack.extend(y.split().map(|half| (x, half)));
                    }
                    continue;
                }
                let center = u.center().midpoint(v.center());
                let ((pa, p), (pb, q)) = (x.contact(a), y.contact(b));
                // The two outlines run counterclockwise, hence both concave arcs run clockwise.
                let turn = ((p - center) / r).cross((q - center) / r);
                if !turn.is_finite() || turn.abs() < 1e-9 {
                    return Err(BridgeError::TooFar);
                }
                let (slot, from, to) = if turn < 0.0 { (&mut found[0], p, q) } else { (&mut found[1], q, p) };
                // Several leaf boxes may contain one contact. Their spread depends on the
                // outline scale even when the bridging radius is very small.
                if slot.is_some_and(|other| other.center.distance(center) > (1e-7 * r).max(4.0 * tol)) {
                    return Err(BridgeError::Bad);
                }
                *slot = Some(Contact { center, a: pa, b: pb, from, to });
            }
        }
    }
    let [Some(ab), Some(ba)] = found else { return Err(BridgeError::TooFar) };
    Ok([ab, ba])
}

fn outside(out: &mut Vec<CubicBez>, sp: &SubPath, from: f64, to: f64) {
    let to = if to < from { to + sp.segment_count() as f64 } else { to };
    let part = slice(sp, (from, to));
    out.extend((0..part.segment_count()).map(|i| part.segment(i)));
}

fn bridge(out: &mut Vec<CubicBez>, here: Contact, other: Contact, r: f64, tol: f64) -> Result<(), BridgeError> {
    let start = out.len();
    arc(out, here.center, r, here.from, here.to, None);
    // Keep each drawn arc on its own side of the bisector, including between its anchors.
    let axis = other.center - here.center;
    let distance = axis.hypot();
    let project = |p: Point| Point::new((p - here.center).dot(axis / distance), 0.0);
    if distance <= tol
        || out.iter().skip(start).any(|c| {
            let projected = CubicBez::new(project(c.p0), project(c.p1), project(c.p2), project(c.p3));
            projected.bounding_box().x1 >= distance * 0.5 - tol
        })
    {
        return Err(BridgeError::TooFar);
    }
    Ok(())
}
