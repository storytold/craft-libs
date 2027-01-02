//! Where a path meets horizontal lines, for finding a point inside it.

use kurbo::{BezPath, ParamCurve, ParamCurveExtrema, PathSeg};

/// The x of every place where `bp` passes from one side of each of `lines` (heights) to the other,
/// in ascending order, with 1 where y grows along `bp` there and -1 where it falls. Between two places,
/// the sum of these numbers up to there is the winding number of a closed `bp`, or its negative. The
/// lines meet the curves themselves, because flattening moves a wall thinner than its tolerance.
pub(crate) fn crossings<const N: usize>(bp: &BezPath, lines: [f64; N]) -> [Vec<(f64, i32)>; N] {
    let mut crossings = [const { Vec::new() }; N];
    for seg in bp.segments() {
        // Between two extrema a segment only rises or only falls, so it meets each line at most once.
        let (mut t0, mut y0) = (0.0, seg.start().y);
        for t1 in seg.extrema().into_iter().chain([1.0]) {
            let y1 = if t1 < 1.0 { seg.eval(t1).y } else { seg.end().y };
            for (&y, xs) in lines.iter().zip(&mut crossings) {
                if (y0 <= y) != (y1 <= y) {
                    xs.push((x_at_height(&seg, t0, t1, y), if y0 <= y { 1 } else { -1 }));
                }
            }
            (t0, y0) = (t1, y1);
        }
    }
    for xs in &mut crossings {
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    crossings
}

/// The x at which `seg` passes height `y` between `t0` and `t1`, two parameters on either side of it
/// between which `seg` only rises or only falls.
fn x_at_height(seg: &PathSeg, mut t0: f64, mut t1: f64, y: f64) -> f64 {
    if let PathSeg::Line(l) = seg {
        return l.p0.x + (y - l.p0.y) / (l.p1.y - l.p0.y) * (l.p1.x - l.p0.x);
    }
    let first = seg.eval(t0).y <= y;
    // 52 halvings bring the two parameters as close together as an `f64` can tell apart near 1.
    for _ in 0..52 {
        let t = 0.5 * (t0 + t1);
        if (seg.eval(t).y <= y) == first { t0 = t } else { t1 = t }
    }
    seg.eval(0.5 * (t0 + t1)).x
}
