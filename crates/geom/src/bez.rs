//! Walking a [`BezPath`] as strokes see it: its subpaths (open or closed), their segments, unit
//! tangents and corners. Shared by the stroke geometry (`vectorcraft-effects`) and the visual
//! bounds and hit testing of strokes (`vectorcraft-doc`).

use kurbo::{BezPath, ParamCurve, ParamCurveDeriv, PathEl, PathSeg, Vec2};

/// Tangents meeting at more than about 1° (this cosine) make a corner: fitted dashes centre on it,
/// variable-width strokes give it the stroke's join and miter spikes grow from it.
pub const CORNER_COS: f64 = 0.9998;

/// `bp` with the move each drawing command straight after a `ClosePath` implies written out: such a
/// command starts from the closed subpath's start, so the continuation is a subpath of its own.
/// [`subpaths`] needs the moves explicit; without them a continuation has no start and is dropped.
pub fn explicit_moves(bp: &BezPath) -> std::borrow::Cow<'_, BezPath> {
    let els = bp.elements();
    let implied = |i: usize| {
        matches!(els.get(i), Some(PathEl::ClosePath)) && matches!(els.get(i + 1), Some(PathEl::LineTo(_) | PathEl::QuadTo(..) | PathEl::CurveTo(..)))
    };
    if !(0..els.len()).any(implied) {
        return std::borrow::Cow::Borrowed(bp);
    }
    let mut out = BezPath::new();
    let mut start = None;
    for (i, el) in els.iter().enumerate() {
        if let PathEl::MoveTo(p) = el {
            start = Some(*p);
        }
        out.push(*el);
        if implied(i)
            && let Some(p) = start
        {
            out.move_to(p);
        }
    }
    std::borrow::Cow::Owned(out)
}

/// Element ranges of the subpaths of `bp` (each with whether it is closed).
pub fn subpaths(bp: &BezPath) -> Vec<(std::ops::Range<usize>, bool)> {
    let els = bp.elements();
    let mut out = vec![];
    let mut start = 0;
    for (i, el) in els.iter().enumerate() {
        match el {
            PathEl::MoveTo(_) if i > start => {
                out.push((start..i, false));
                start = i;
            }
            PathEl::ClosePath => {
                out.push((start..i + 1, true));
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < els.len() {
        out.push((start..els.len(), false));
    }
    // A lone MoveTo (or a MoveTo straight after a ClosePath) draws nothing.
    out.retain(|(r, _)| r.len() > 1);
    out
}

/// The segments of one subpath (`els` starts with its MoveTo; a ClosePath adds the closing line).
pub fn segments(els: &[PathEl]) -> Vec<PathSeg> {
    kurbo::segments(els.iter().copied()).collect()
}

/// Whether `s` has length: a segment all of whose points coincide has none, and no direction.
pub fn has_length(s: &PathSeg) -> bool {
    match s {
        PathSeg::Line(l) => l.p1 != l.p0,
        PathSeg::Quad(q) => q.p1 != q.p0 || q.p2 != q.p0,
        PathSeg::Cubic(c) => c.p1 != c.p0 || c.p2 != c.p0 || c.p3 != c.p0,
    }
}

/// Unit tangent of `s` at `t`, robust at ends where control points coincide with the end point.
pub fn tangent(s: &PathSeg, t: f64) -> Vec2 {
    let d = match s {
        PathSeg::Line(l) => l.p1 - l.p0,
        PathSeg::Quad(q) => {
            let v = q.deriv().eval(t).to_vec2();
            if v.hypot() > 1e-9 { v } else { q.p2 - q.p0 }
        }
        PathSeg::Cubic(c) => {
            let v = c.deriv().eval(t).to_vec2();
            if v.hypot() > 1e-9 {
                v
            } else if t < 0.5 {
                // The first control point that differs from the start gives the direction.
                [c.p2, c.p3].into_iter().map(|p| p - c.p0).find(|v| v.hypot() > 1e-9).unwrap_or_default()
            } else {
                [c.p1, c.p0].into_iter().map(|p| c.p3 - p).find(|v| v.hypot() > 1e-9).unwrap_or_default()
            }
        }
    };
    unit(d)
}

/// `v` normalised, or +x when it has no length.
pub fn unit(v: Vec2) -> Vec2 {
    let h = v.hypot();
    if h > 1e-12 { v / h } else { Vec2::new(1.0, 0.0) }
}

/// Do segments `a` and `b` (`b` following `a`) meet at a corner?
pub fn kink(a: &PathSeg, b: &PathSeg) -> bool {
    tangent(a, 1.0).dot(tangent(b, 0.0)) < CORNER_COS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subpaths_and_tangents() {
        let mut bp = BezPath::new();
        bp.move_to((0.0, 0.0));
        bp.line_to((10.0, 0.0));
        bp.line_to((10.0, 10.0));
        bp.close_path();
        bp.move_to((20.0, 0.0));
        bp.curve_to((20.0, 0.0), (30.0, 0.0), (30.0, 10.0));
        let subs = subpaths(&bp);
        assert_eq!(subs, vec![(0..4, true), (4..6, false)]);
        let segs = segments(&bp.elements()[subs[0].0.clone()]);
        assert_eq!(segs.len(), 3, "the close adds a segment");
        assert!(kink(&segs[0], &segs[1]));
        let c = segments(&bp.elements()[subs[1].0.clone()]);
        // A handle on its anchor: the direction comes from the next control point.
        assert_eq!(tangent(&c[0], 0.0), Vec2::new(1.0, 0.0));
        assert_eq!(tangent(&c[0], 1.0), Vec2::new(0.0, 1.0));
        assert_eq!(unit(Vec2::ZERO), Vec2::new(1.0, 0.0));
    }

    /// A drawing command straight after a close starts from the closed subpath's start, as its own
    /// subpath, and is not dropped.
    #[test]
    fn a_command_after_a_close_continues_from_the_subpath_start() {
        // M 0 0 L 10 0 L 10 10 Z L 20 0, with no move after the close.
        let mut bp = BezPath::new();
        bp.move_to((0.0, 0.0));
        bp.line_to((10.0, 0.0));
        bp.line_to((10.0, 10.0));
        bp.close_path();
        bp.line_to((20.0, 0.0));
        let bp = explicit_moves(&bp);
        let subs = subpaths(&bp);
        assert_eq!(subs.len(), 2);
        let tail = segments(&bp.elements()[subs[1].0.clone()]);
        assert_eq!(tail, vec![PathSeg::Line(kurbo::Line::new((0.0, 0.0), (20.0, 0.0)))]);
        // A path with its moves written out is left as it is.
        let plain = BezPath::from_svg("M 0 0 L 10 0 Z M 5 5 L 6 6").unwrap();
        assert!(matches!(explicit_moves(&plain), std::borrow::Cow::Borrowed(_)));
    }

    /// A quadratic whose three points coincide has no length; one whose middle point lies off its
    /// coinciding ends has length.
    #[test]
    fn a_quad_has_length_unless_its_points_coincide() {
        use kurbo::{Point, QuadBez};
        let (p, q) = (Point::new(3.0, 4.0), Point::new(9.0, -2.0));
        assert!(!has_length(&PathSeg::Quad(QuadBez::new(p, p, p))));
        assert!(has_length(&PathSeg::Quad(QuadBez::new(p, q, p))));
        assert!(has_length(&PathSeg::Quad(QuadBez::new(p, p, q))));
    }
}
