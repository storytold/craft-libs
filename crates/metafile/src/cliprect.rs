//! Clipping drawn output to a convex device polygon (EMF+ clip rectangles, and clip paths and
//! regions that are convex; `plusclip.rs` keeps the others as clip paths). Shapes wholly inside
//! pass unchanged; shapes crossing the edge are flattened and cut: fills with Sutherland–Hodgman
//! per subpath, outlines with Cyrus–Beck per segment. Bitmaps are cropped (and masked outside a
//! non-rectangular polygon) and text gets the polygon's bounding rectangle.

use crate::LineStyle;
use crate::budget;
use crate::canvas::Raw;
use crate::dib::Rgba;
use crate::geom::{Op, P};
use std::cmp::Ordering;

/// Line segments per Bézier when a crossing shape is flattened.
const CURVE_STEPS: usize = 16;

/// Point-against-edge tests one clipped item may cost (all its subpaths together); an item over
/// it is dropped, as a single polygon over it already was.
const MAX_CLIP_WORK: usize = 1_000_000;

/// The same allowance for intersecting two clip regions, a budget of its own: two convex
/// 1,000-gons cost about 1.5 million tests once the cut polygon has grown.
pub(crate) const MAX_AREA_CLIP_WORK: usize = 4 * MAX_CLIP_WORK;

/// The bounding box `[l, t, r, b]` of the points in `ops` (control points included).
pub(crate) fn ops_bbox(ops: &[Op]) -> Option<[f64; 4]> {
    let mut b: Option<[f64; 4]> = None;
    let mut add = |p: P| {
        let v = b.get_or_insert([p.0, p.1, p.0, p.1]);
        *v = [v[0].min(p.0), v[1].min(p.1), v[2].max(p.0), v[3].max(p.1)];
    };
    for op in ops {
        match *op {
            Op::M(p) | Op::L(p) => add(p),
            Op::C(a, c, d) => {
                add(a);
                add(c);
                add(d);
            }
            Op::Z => {}
        }
    }
    b
}

pub(crate) fn intersect(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let r = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    // An empty intersection stays empty (zero size) so it clips everything away.
    if r[2] < r[0] || r[3] < r[1] { [r[0], r[1], r[0], r[1]] } else { r }
}

/// A rectangle `[l, t, r, b]` as a polygon.
pub(crate) fn rect_poly([l, t, r, b]: [f64; 4]) -> Vec<P> {
    vec![(l, t), (r, t), (r, b), (l, b)]
}

/// The bounding box of a point list.
pub(crate) fn pts_bbox(pts: &[P]) -> Option<[f64; 4]> {
    let (&f, rest) = pts.split_first()?;
    Some(rest.iter().fold([f.0, f.1, f.0, f.1], |v, p| [v[0].min(p.0), v[1].min(p.1), v[2].max(p.0), v[3].max(p.1)]))
}

/// Positive when `p` is to one side of the line from `a` to `b`, negative when it is to the other.
pub(crate) fn cross(a: P, b: P, p: P) -> f64 {
    (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
}

/// The side of the edge that holds `p`, with only the error of the cross product treated as zero.
fn side_of(a: P, b: P, p: P) -> Option<Ordering> {
    let left = (b.0 - a.0) * (p.1 - a.1);
    let right = (b.1 - a.1) * (p.0 - a.0);
    let turn = left - right;
    if !turn.is_finite() {
        return None;
    }
    let roundoff = left.abs().max(right.abs()) * (8.0 * f64::EPSILON);
    Some(if turn.abs() <= roundoff { Ordering::Equal } else { turn.total_cmp(&0.0) })
}

/// A convex clip polygon with positive orientation, or None when its convexity is uncertain.
/// Duplicate points and collinear points along axis-aligned edges are dropped.
pub(crate) fn convex(pts: &[P]) -> Option<Vec<P>> {
    let mut v: Vec<P> = Vec::with_capacity(pts.len());
    for &p in pts {
        if !(p.0.is_finite() && p.1.is_finite()) {
            return None;
        }
        if v.last() != Some(&p) {
            v.push(p);
        }
    }
    while v.len() > 1 && v.first() == v.last() {
        v.pop();
    }
    let n = v.len();
    if n < 3 {
        return None;
    }
    let mut orientation = None;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let (a, b, c) = (v[(i + n - 1) % n], v[i], v[(i + 1) % n]);
        let side = side_of(a, b, c)?;
        if side == Ordering::Equal {
            // Equal coordinates prove an axis-aligned straight edge. A diagonal within the
            // roundoff bound can still contain a real corner, so keep the original path there.
            if (a.0 == b.0 && b.0 == c.0) || (a.1 == b.1 && b.1 == c.1) {
                continue;
            }
            return None;
        }
        if orientation.is_some_and(|first| first != side) {
            return None;
        }
        orientation = Some(side);
        out.push(v[i]);
    }
    if orientation == Some(Ordering::Less) {
        out.reverse();
    }
    (out.len() >= 3 && !crosses_itself(&out)).then_some(out)
}

/// Whether a polygon that always turns the same way goes round more than once, as a five-pointed
/// star drawn in one stroke does: its corners then turn by more than one full circle together.
fn crosses_itself(pts: &[P]) -> bool {
    let n = pts.len();
    let turn = |i: usize| {
        let (a, b, c) = (pts[i], pts[(i + 1) % n], pts[(i + 2) % n]);
        let (u, v) = ((b.0 - a.0, b.1 - a.1), (c.0 - b.0, c.1 - b.1));
        (u.0 * v.1 - u.1 * v.0).atan2(u.0 * v.0 + u.1 * v.1)
    };
    (0..n).map(turn).sum::<f64>() > 1.5 * std::f64::consts::TAU
}

/// `x + y` rounded, and what the rounding left out.
fn sum_and_error(x: f64, y: f64) -> (f64, f64) {
    let sum = x + y;
    let added = sum - x;
    (sum, (x - (sum - added)) + (y - added))
}

/// The side of the edge that holds `p`, without rounding: [`side_of`], and where that is too close to zero to tell,
/// the sign of the exact cross product.
pub(crate) fn exact_side(a: P, b: P, p: P) -> Option<Ordering> {
    let side = side_of(a, b, p)?;
    if side != Ordering::Equal {
        return Some(side);
    }
    // On the line of a horizontal or vertical edge the coordinates themselves tell the side.
    if a.0 == b.0 {
        return if b.1 > a.1 { a.0.partial_cmp(&p.0) } else { p.0.partial_cmp(&a.0) };
    }
    if a.1 == b.1 {
        return if b.0 > a.0 { p.1.partial_cmp(&a.1) } else { a.1.partial_cmp(&p.1) };
    }
    // Products of very small coordinates would lose their errors; a power of two changes no digit.
    let small = [a, b, p].iter().all(|q| q.0.abs().max(q.1.abs()) < 2f64.powi(-300));
    let [a, b, p] = [a, b, p].map(|q| if small { (q.0 * 2f64.powi(600), q.1 * 2f64.powi(600)) } else { q });
    let (dx, dy) = (sum_and_error(b.0, -a.0), sum_and_error(b.1, -a.1));
    let (px, py) = (sum_and_error(p.0, -a.0), sum_and_error(p.1, -a.1));
    // The exact cross product is the sum of 16 numbers: each product of two parts is its rounded value and its error.
    // `parts` holds the exact sum so far, smallest part first, so its last part that is not zero has its sign
    // (Shewchuk, "Adaptive Precision Floating-Point Arithmetic", 1997: https://doi.org/10.1007/PL00009321).
    let mut parts = [0.0; 16];
    let mut len = 0;
    let mut add = |term: f64| {
        let mut carry = term;
        for part in &mut parts[..len] {
            (carry, *part) = sum_and_error(carry, *part);
        }
        parts[len] = carry;
        len += 1;
    };
    for (edge, offset) in [(dx, py), ((-dy.0, -dy.1), px)] {
        for (u, v) in [(edge.1, offset.1), (edge.1, offset.0), (edge.0, offset.1), (edge.0, offset.0)] {
            let product = u * v;
            add(u.mul_add(v, -product));
            add(product);
        }
    }
    let turn = parts.iter().rev().copied().find(|part| *part != 0.0).unwrap_or(0.0);
    turn.is_finite().then(|| turn.total_cmp(&0.0))
}

fn inside_poly(clip: &[P], p: P) -> bool {
    (0..clip.len()).all(|i| exact_side(clip[i], clip[(i + 1) % clip.len()], p).is_some_and(Ordering::is_ge))
}

/// Whether the clip polygon is an axis-aligned rectangle.
pub(crate) fn is_rect(clip: &[P]) -> bool {
    pts_bbox(clip).is_some_and(|b| clip.len() == 4 && clip.iter().all(|p| (p.0 == b[0] || p.0 == b[2]) && (p.1 == b[1] || p.1 == b[3])))
}

/// Sutherland–Hodgman: `poly` cut by convex `clip`, charging each point visited against each clip
/// edge to `budget`: the polygon
/// can gain a vertex at every edge, so its cost isn't known from its input size alone. `None`
/// once the budget is spent.
pub(crate) fn clip_polygon_within(poly: &[P], clip: &[P], budget: &mut usize) -> Option<Vec<P>> {
    let mut poly = poly.to_vec();
    for i in 0..clip.len() {
        // The work actually done: this edge visits the polygon as it now stands.
        if poly.len() > *budget {
            *budget = 0;
            return None;
        }
        *budget -= poly.len();
        let (a, b) = (clip[i], clip[(i + 1) % clip.len()]);
        let keep = |p: P| cross(a, b, p) >= 0.0;
        let cut = |p: P, q: P| {
            let (cp, cq) = (cross(a, b, p), cross(a, b, q));
            // Interpolate from the closer endpoint. If it is on the edge, keep that point exactly.
            // Starting from the farther endpoint can round a crossing past a near-edge vertex.
            let (near, far, fnear, ffar) = if cp.abs() <= cq.abs() { (p, q, cp, cq) } else { (q, p, cq, cp) };
            let t = fnear / (fnear - ffar);
            (near.0 + (far.0 - near.0) * t, near.1 + (far.1 - near.1) * t)
        };
        let mut next = Vec::with_capacity(poly.len() + 4);
        for j in 0..poly.len() {
            let (p, q) = (poly[(j + poly.len() - 1) % poly.len()], poly[j]);
            match (keep(p), keep(q)) {
                (true, true) => next.push(q),
                (true, false) => next.push(cut(p, q)),
                (false, true) => {
                    next.push(cut(p, q));
                    next.push(q);
                }
                (false, false) => {}
            }
        }
        poly = next;
        if poly.is_empty() {
            break;
        }
    }
    Some(poly)
}

fn disjoint(b: [f64; 4], c: [f64; 4]) -> bool {
    b[2] < c[0] || b[0] > c[2] || b[3] < c[1] || b[1] > c[3] || c[2] <= c[0] || c[3] <= c[1]
}

/// Whether a clip polygon leaves nothing of an item with the box `b`.
pub(crate) fn misses(b: [f64; 4], clip: &[P]) -> bool {
    clip.len() < 3 || pts_bbox(clip).is_none_or(|c| disjoint(b, c))
}

fn bbox_inside(b: [f64; 4], clip: &[P]) -> bool {
    rect_poly(b).into_iter().all(|p| inside_poly(clip, p))
}

/// Clips one drawn item to a convex device polygon; a shape that is both filled and stroked comes
/// back as two items. An empty polygon clips everything away. An item whose cutting the file's work
/// budget does not cover goes, and leaves the budget empty.
pub(crate) fn clip_raw(mut raw: Raw, clip: &[P]) -> Vec<Raw> {
    let Some(cb) = pts_bbox(clip).filter(|_| clip.len() >= 3) else { return Vec::new() };
    raw.lead_cubic();
    match raw {
        Raw::Path { ops, fill, stroke, line, even_odd, region } => {
            let Some(b) = ops_bbox(&ops) else { return Vec::new() };
            if bbox_inside(b, clip) {
                return vec![Raw::Path { ops, fill, stroke, line, even_odd, region }];
            }
            if disjoint(b, cb) {
                return Vec::new();
            }
            let subs = flatten(&ops);
            // One allowance for the fill and the stroke together; the item goes once it is spent.
            budget::within(MAX_CLIP_WORK, |left| {
                let mut out = Vec::new();
                if fill.is_some() {
                    let Some(f) = clip_fill(&subs, clip, left) else { return Vec::new() };
                    if !f.is_empty() {
                        out.push(Raw::Path { ops: f, fill, stroke: None, line: LineStyle::default(), even_odd, region: region.clone() });
                    }
                }
                if stroke.is_some() {
                    let Some(s) = clip_stroke(&subs, clip, left) else { return Vec::new() };
                    if !s.is_empty() {
                        out.push(Raw::Path { ops: s, fill: None, stroke, line, even_odd, region });
                    }
                }
                out
            })
        }
        Raw::Pattern { ops, even_odd, tile, region } => {
            let Some(b) = ops_bbox(&ops) else { return Vec::new() };
            if bbox_inside(b, clip) {
                return vec![Raw::Pattern { ops, even_odd, tile, region }];
            }
            if disjoint(b, cb) {
                return Vec::new();
            }
            let subs = flatten(&ops);
            let f = budget::within(MAX_CLIP_WORK, |left| clip_fill(&subs, clip, left)).unwrap_or_default();
            if f.is_empty() { Vec::new() } else { vec![Raw::Pattern { ops: f, even_odd, tile, region }] }
        }
        Raw::Bitmap { rect, xf, mapped_bounds, img, region } => {
            // A turned or skewed bitmap is not cut: it stays whole inside the clip and goes otherwise.
            if xf[1] != 0.0 || xf[2] != 0.0 {
                // Adding a rounded affine delta back to its origin can lose the original edge.
                let bounds = mapped_bounds.or_else(|| {
                    let corners =
                        [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|(u, v)| (xf[0] * u + xf[2] * v + xf[4], xf[1] * u + xf[3] * v + xf[5]));
                    pts_bbox(&corners)
                });
                return if bounds.is_some_and(|b| bbox_inside(b, clip)) {
                    vec![Raw::Bitmap { rect, xf, mapped_bounds, img, region }]
                } else {
                    Vec::new()
                };
            }
            crop(rect, img, clip)
                .map(|(r, img)| vec![Raw::Bitmap { rect: r, xf: [r[2], 0.0, 0.0, r[3], r[0], r[1]], mapped_bounds: None, img, region }])
                .unwrap_or_default()
        }
        Raw::Text { text: mut t, region } => {
            // Text clips to a rectangle: the one around the polygon.
            let cur = t.clip.map_or(cb, |[a, b, d, e]| intersect(cb, [f64::from(a), f64::from(b), f64::from(d), f64::from(e)]));
            t.clip = Some(cur.map(|v| v as f32));
            vec![Raw::Text { text: t, region }]
        }
    }
}

/// The points a Bézier from `p0` is flattened into, without `p0` itself.
fn curve_points(p0: P, a: P, b: P, d: P) -> impl Iterator<Item = P> {
    (1..=CURVE_STEPS).map(move |i| {
        let t = i as f64 / CURVE_STEPS as f64;
        let u = 1.0 - t;
        let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
        (k[0] * p0.0 + k[1] * a.0 + k[2] * b.0 + k[3] * d.0, k[0] * p0.1 + k[1] * a.1 + k[2] * b.1 + k[3] * d.1)
    })
}

/// Subpaths as point lists with their closed flag.
pub(crate) fn flatten(ops: &[Op]) -> Vec<(Vec<P>, bool)> {
    let mut subs: Vec<(Vec<P>, bool)> = Vec::new();
    for op in ops {
        match *op {
            Op::M(p) => subs.push((vec![p], false)),
            Op::L(p) => match subs.last_mut() {
                Some(s) => s.0.push(p),
                None => subs.push((vec![p], false)),
            },
            Op::C(a, b, d) => {
                if subs.is_empty() {
                    subs.push((vec![a], false));
                }
                if let Some((points, _)) = subs.last_mut()
                    && let Some(&start) = points.last()
                {
                    points.extend(curve_points(start, a, b, d));
                }
            }
            Op::Z => {
                if let Some(s) = subs.last_mut() {
                    s.1 = true;
                    // Drawing after a close starts from the subpath's first point.
                    let first = s.0.first().copied();
                    if let Some(f) = first {
                        subs.push((vec![f], false));
                    }
                }
            }
        }
    }
    subs.retain(|s| s.0.len() > 1);
    subs
}

/// The clipped fill of every subpath, its clipping work charged to `budget` with that of the
/// stroke: `None` (the whole item goes) once it is spent.
fn clip_fill(subs: &[(Vec<P>, bool)], clip: &[P], budget: &mut usize) -> Option<Vec<Op>> {
    let mut ops = Vec::new();
    for (pts, _) in subs {
        let poly = clip_polygon_within(pts, clip, budget)?;
        if poly.len() >= 3 {
            ops.push(Op::M(poly[0]));
            ops.extend(poly[1..].iter().map(|p| Op::L(*p)));
            ops.push(Op::Z);
        }
    }
    Some(ops)
}

/// The clipped outline of every subpath; `None` once `budget` is spent.
fn clip_stroke(subs: &[(Vec<P>, bool)], clip: &[P], budget: &mut usize) -> Option<Vec<Op>> {
    let mut ops = Vec::new();
    for (pts, closed) in subs {
        let mut pts = pts.clone();
        if *closed && let Some(&f) = pts.first() {
            pts.push(f);
        }
        let mut last: Option<P> = None;
        for w in pts.windows(2) {
            let Some((a, b)) = segment(w[0], w[1], clip, budget)? else {
                last = None;
                continue;
            };
            if last != Some(a) {
                ops.push(Op::M(a));
            }
            ops.push(Op::L(b));
            last = Some(b);
        }
    }
    Some(ops)
}

/// Cyrus–Beck: the part of segment `a`–`b` inside convex `clip`, one unit of `budget` per clip edge
/// visited; the outer `None` is a spent budget.
fn segment(a: P, b: P, clip: &[P], budget: &mut usize) -> Option<Option<(P, P)>> {
    let d = (b.0 - a.0, b.1 - a.1);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for i in 0..clip.len() {
        *budget = budget.checked_sub(1)?;
        let (e0, e1) = (clip[i], clip[(i + 1) % clip.len()]);
        // An end on the edge stays inside where the rounded crossing below would put it past the edge.
        if let (Some(from), Some(to)) = (exact_side(e0, e1, a), exact_side(e0, e1, b)) {
            if from.is_ge() && to.is_ge() {
                continue;
            }
            if from.is_lt() && to.is_lt() {
                return Some(None);
            }
        }
        // Inside is cross(e0, e1, p) >= 0, linear in t along the segment.
        let f0 = cross(e0, e1, a);
        let df = (e1.0 - e0.0) * d.1 - (e1.1 - e0.1) * d.0;
        if df == 0.0 {
            if f0 < 0.0 {
                return Some(None);
            }
        } else {
            let t = -f0 / df;
            if df > 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
    }
    Some((t0 <= t1).then_some(((a.0 + d.0 * t0, a.1 + d.1 * t0), (a.0 + d.0 * t1, a.1 + d.1 * t1))))
}

/// Point-in-polygon tests (pixels times clip corners) spent masking one bitmap to a clip that is
/// not a rectangle. A bitmap that would take more is left out.
pub(crate) const MAX_MASK_WORK: usize = 5_000_000;
/// Those tests charged as one step of the file's work, which leaves room for hundreds of pictures cut
/// to a circle.
const TESTS_PER_STEP: usize = 8;

/// Crops a bitmap drawn into `rect` = `[x, y, w, h]` (device, positive extents) to the clip
/// polygon's box; pixels outside a non-rectangular polygon turn transparent.
pub(crate) fn crop(rect: [f64; 4], img: Rgba, clip: &[P]) -> Option<([f64; 4], Rgba)> {
    let [x, y, w, h] = rect;
    let b = [x, y, x + w, y + h];
    if bbox_inside(b, clip) {
        return Some((rect, img));
    }
    let c = pts_bbox(clip)?;
    if disjoint(b, c) || w <= 0.0 || h <= 0.0 || img.w == 0 || img.h == 0 {
        return None;
    }
    let i = intersect(b, c);
    let (kx, ky) = (img.w as f64 / w, img.h as f64 / h);
    let x0 = (((i[0] - x) * kx).floor().max(0.0) as usize).min(img.w);
    let x1 = (((i[2] - x) * kx).ceil().max(0.0) as usize).min(img.w);
    let y0 = (((i[1] - y) * ky).floor().max(0.0) as usize).min(img.h);
    let y1 = (((i[3] - y) * ky).ceil().max(0.0) as usize).min(img.h);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let mask = !is_rect(clip);
    let total_pixels = (x1 - x0).saturating_mul(y1 - y0);
    let tests = if mask { total_pixels.saturating_mul(clip.len()) } else { 0 };
    if tests > MAX_MASK_WORK || !budget::spend_all(tests.div_ceil(TESTS_PER_STEP)) {
        return None;
    }
    let mut px = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for row in y0..y1 {
        let s = (row * img.w + x0) * 4;
        let start = px.len();
        px.extend_from_slice(img.px.get(s..s + (x1 - x0) * 4)?);
        if mask {
            let cy = y + (row as f64 + 0.5) / ky;
            for (k, p) in px[start..].as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let cx = x + ((x0 + k) as f64 + 0.5) / kx;
                if !inside_poly(clip, (cx, cy)) {
                    p[3] = 0;
                }
            }
        }
    }
    let out = [x + x0 as f64 / kx, y + y0 as f64 / ky, (x1 - x0) as f64 / kx, (y1 - y0) as f64 / ky];
    Some((out, Rgba { w: x1 - x0, h: y1 - y0, px }))
}
