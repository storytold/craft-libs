//! The Curvature Pen's handles through a list of anchors.
//!
//! One rule draws, previews and edits Curvature paths everywhere: the pen draft's Curvature mode,
//! `BezierTool::Curvature` on finished paths, `EditSubpath::reflow`, and an app's engine.

use std::ops::RangeInclusive;

use kurbo::{Point, Vec2};

/// The range a Curvature insert's segment parameter `t` is clamped to, so an anchor added right
/// at a segment's end still lands inside it (PhotoCraft's Curvature press). Add Anchor Point and
/// Auto Add take the hit's `t` as it is.
// pc: crates/ui-egui/src/tools/direct_select.rs:418 (`t.clamp(0.01, 0.99)`).
pub const CURVATURE_T_RANGE: RangeInclusive<f64> = 0.01..=0.99;

/// [`curvature_handles`] over all anchors, carrying kept knots over when the draft extends the
/// kept run of an open path: the tail from the last kept knot is recomputed as an open run, kept
/// knots keep their anchors and handles except the last kept knot's out handle and, when closed,
/// knot 0's in handle (put in line with its kept out handle, else with the next kept knot's in
/// handle, else its anchor). One entry per anchor.
pub fn carried_handles(anchors: &[Point], corners: &[bool], closed: bool, kept: &[(Point, Point)]) -> Vec<(Point, Point)> {
    // pc: crates/ui-egui/src/tools/vector_ui/curvature.rs:11-56 `curvature_refresh` (#10726, #10744).
    let mut handles = curvature_handles(anchors, corners, closed);
    let corner = |i: usize| corners.get(i).copied().unwrap_or(false);
    let last = kept.len().saturating_sub(1);
    let extended = anchors.len() > kept.len();
    if extended && !closed && !kept.is_empty() && !corner(last) {
        // As in Photoshop, a path carried on is a new Curvature run from its end. At a corner one starts anyway.
        let run = curvature_handles(anchors.get(last..).unwrap_or_default(), corners.get(last..).unwrap_or_default(), false);
        for (slot, fresh) in handles.iter_mut().skip(last).zip(run) {
            *slot = fresh;
        }
    }
    for (i, &(was_in, was_out)) in kept.iter().enumerate() {
        let Some(slot) = handles.get_mut(i) else { break };
        let (keep_in, keep_out) = (!(closed && i == 0), !(extended && i == last));
        if keep_in {
            slot.0 = was_in;
        }
        if keep_out {
            slot.1 = was_out;
        }
        if !keep_in && keep_out && !corner(i) {
            // An out handle on its anchor gives no direction: the kept segment leaves towards its next control point,
            // else the next anchor, so the bent in handle comes from the far side and the knot stays smooth.
            let across = kept.get(i + 1).zip(anchors.get(i + 1)).map(|(next, &anchor)| [next.0, anchor]);
            let toward = std::iter::once(slot.1).chain(across.into_iter().flatten());
            if let Some(h) = toward.filter_map(|from| in_line(anchors[i], from, slot.0)).next() {
                slot.0 = h;
            }
        }
    }
    handles
}

/// A handle as long as `bent` from `anchor`, on the far side of it from `kept`; `None` when `kept` lies on the anchor
/// and gives no direction.
fn in_line(anchor: Point, kept: Point, bent: Point) -> Option<Point> {
    let d = anchor - kept;
    let len = d.hypot();
    if !(len > 1e-9 && len.is_finite()) {
        return None;
    }
    let reach = bent.distance(anchor);
    reach.is_finite().then(|| anchor + d / len * reach)
}

/// The Curvature Pen's handles for `anchors`: for each anchor its (in, out) handle points, so the
/// curve passes smoothly through every anchor.
///
/// - Every smooth anchor gets a tangent and a curvature from the anchors at most two away (an open end: three): the
///   kappa-curve through them (Yan, Schiller, Wilensky, Carr and Schaefer, "κ-Curves: Interpolation
///   at Local Maximum Curvature", 2017), whose curvature peaks at the anchors. An anchor that is
///   evenly placed between its neighbours moves towards the circle through the three, as far as the
///   circles of the anchors beside it agree, so evenly spaced anchors on a circle give that circle (a
///   closed three only come close).
/// - Each segment is the cubic with those tangents and, as far as one exists, those curvatures at its ends.
/// - `corners[i]` true makes anchor `i` a corner point, which splits the curve: each part between two corners (or a
///   corner and an open path's end) is the open curve its anchors give alone, and the corner has the end handle of the
///   part on either side. An index past `corners` is smooth.
/// - A part of two anchors is straight: handles a third of the way long, or on their anchors between two corners.
/// - The ends of an open path have no handle on their outer side, and none at all when marked as corners.
/// - Fewer than three anchors give straight segments: every handle on its anchor.
/// - An anchor where the path turns back on a line that the anchors around it share has both handles on itself.
/// - A handle towards a coincident point is on the anchor, never NaN.
///
/// The result has one entry per anchor.
pub fn curvature_handles(anchors: &[Point], corners: &[bool], closed: bool) -> Vec<(Point, Point)> {
    let n = anchors.len();
    let mut handles: Vec<(Point, Point)> = anchors.iter().map(|&a| (a, a)).collect();
    if n < 3 {
        return handles;
    }
    let corner = |i: usize| corners.get(i).copied().unwrap_or(false);
    let end = |i: usize| !closed && (i == 0 || i + 1 == n);
    // Where the curve is cut, as positions along it: past `n - 1` they go around a closed one.
    let mut cuts: Vec<usize> = (0..n).filter(|&i| corner(i) || end(i)).collect();
    if let (true, Some(&first)) = (closed, cuts.first()) {
        cuts.push(first + n);
    }
    if cuts.is_empty() {
        solve_run(&mut handles, anchors, &(0..n).collect::<Vec<_>>(), true);
    }
    for cut in cuts.windows(2) {
        let run: Vec<usize> = (cut[0]..=cut[1]).map(|i| i % n).collect();
        if let [i, j] = run[..] {
            if !(corner(i) && corner(j)) {
                let third = (anchors[j] - anchors[i]) / 3.0;
                handles[i].1 = anchors[i] + third;
                handles[j].0 = anchors[j] - third;
            }
        } else {
            solve_run(&mut handles, anchors, &run, false);
        }
    }
    for i in (0..n).filter(|&i| corner(i) && end(i)) {
        handles[i] = (anchors[i], anchors[i]);
    }
    handles
}

/// Whether the in and out handle of anchor `i` of `n` are not the curve's to set when a finished path is edited, as they
/// may be set by hand: those of a corner point at an open path's end, towards another corner, or of a path of two
/// anchors. [`curvature_handles`] has no curve there and gives the anchor.
pub fn keeps_handles(n: usize, corners: &[bool], closed: bool, i: usize) -> (bool, bool) {
    let corner = |i: usize| corners.get(i).copied().unwrap_or(false);
    if i >= n || !corner(i) {
        return (false, false);
    }
    if n < 3 || (!closed && (i == 0 || i + 1 == n)) {
        return (true, true);
    }
    (corner((i + n - 1) % n), corner((i + 1) % n))
}

/// Writes the handles of the curve through three or more anchors, `run` their indices in order.
fn solve_run(handles: &mut [(Point, Point)], anchors: &[Point], run: &[usize], closed: bool) {
    let points: Vec<Point> = run.iter().map(|&i| anchors[i]).collect();
    let frames = frames(&points, closed);
    for k in 0..if closed { run.len() } else { run.len() - 1 } {
        let next = (k + 1) % run.len();
        let (a, b) = segment_lengths(points[next] - points[k], frames[k], frames[next]);
        handles[run[k]].1 = points[k] + frames[k].tangent * a;
        handles[run[next]].0 = points[next] - frames[next].tangent * b;
    }
}

/// The curve at an anchor: its unit direction and signed curvature, infinite where it turns back on a line.
#[derive(Clone, Copy)]
struct Frame {
    tangent: Vec2,
    curvature: f64,
}

impl Frame {
    /// The frame, or `None` when it gives no direction.
    fn new(direction: Vec2, curvature: f64) -> Option<Self> {
        let tangent = direction / direction.hypot();
        (tangent.is_finite() && curvature.is_finite()).then_some(Self { tangent, curvature })
    }
}

/// The circle through an inner anchor and its two neighbours.
#[derive(Clone, Copy)]
struct Arc {
    center: Point,
    /// Signed, 1 / radius.
    curvature: f64,
    /// How far the anchor's frame moves to this circle, 0 to 1.
    share: f64,
}

impl Arc {
    fn through(a: Point, b: Point, c: Point) -> Option<Self> {
        let (u, v, w) = (a - b, c - b, c - a);
        let (uu, vv, ww) = (u.hypot2(), v.hypot2(), w.hypot2());
        let (cross, lengths) = (v.cross(u), u.hypot() * v.hypot());
        if cross.abs() <= FLAT * lengths || ww <= FLAT * (uu + vv) {
            return None;
        }
        let center = b + Vec2::new(v.y * uu - u.y * vv, u.x * vv - v.x * uu) / (-2.0 * cross);
        // Full for an anchor above the middle of its neighbours' chord, none past the chord's ends; an apex sharper
        // than a right angle fades it (fitted to the curves this follows).
        let even = (1.0 - (uu - vv).abs() / ww).max(0.0);
        let sharp = if u.dot(v) > 0.0 { (cross / lengths).powi(6) } else { 1.0 };
        Some(Self { center, curvature: cross.signum() / (center - b).hypot(), share: even * sharp })
    }

    /// `frame` at `at` (a point of the circle) moved to the circle by `share`.
    fn blend(&self, frame: Frame, at: Point, share: f64) -> Frame {
        let r = at - self.center;
        let tangent = Vec2::new(-r.y, r.x) * self.curvature;
        let (t, k) = (frame.tangent * (1.0 - share) + tangent * share, frame.curvature * (1.0 - share) + self.curvature * share);
        Frame::new(t, k).unwrap_or(frame)
    }
}

/// Directions and areas below this share of their lengths count as flat.
const FLAT: f64 = 1e-9;

/// Whether `a`, `b` and `c` lie on one line.
fn flat(a: Point, b: Point, c: Point) -> bool {
    let (u, v) = (a - b, c - b);
    v.cross(u).abs() <= FLAT * u.hypot() * v.hypot()
}

/// The frame at `b` of anchors on one line when the path turns back there. It is the one an ever narrower turn comes
/// to, across the path and without a radius, so the curve does not jump as the anchors come into line. (With an anchor
/// off the line, the kappa-curve gives the turn its width.)
fn fold(a: Point, b: Point, c: Point) -> Option<Frame> {
    let (u, v) = (a - b, c - b);
    let tangent = Vec2::new(u.y, -u.x) / u.hypot();
    (u.dot(v) > 0.0 && tangent.is_finite()).then_some(Frame { tangent, curvature: f64::INFINITY })
}

/// The curve's frame at every one of three or more `anchors`.
fn frames(anchors: &[Point], closed: bool) -> Vec<Frame> {
    let n = anchors.len();
    let at = |i: usize| anchors[i % n];
    let inner = |i: usize| closed || (i > 0 && i + 1 < n);
    let arcs: Vec<Option<Arc>> = (0..n).map(|i| inner(i).then(|| Arc::through(at(i + n - 1), at(i), at(i + 1))).flatten()).collect();
    // The neighbours' circles must bend the same way about as much, else the anchor keeps the kappa-curve.
    let share = |i: usize, arc: &Arc| {
        let agree = |j: usize| match arcs[j % n] {
            _ if !inner(j % n) => 1.0,
            Some(other) => (other.curvature / arc.curvature).min(arc.curvature / other.curvature).max(0.0),
            None => 0.0,
        };
        arc.share * agree(i + n - 1) * agree(i + 1)
    };
    // `i`: the inner anchor whose circle and kappa-curve give the frame at `k`, itself or the open end beside it.
    let frame = |k: usize, i: usize| {
        let first = if closed { i + n - 2 } else { i.saturating_sub(2) };
        let last = if closed { i + n + 2 } else { (i + 2).min(n - 1) };
        let run: Vec<Point> = (first..=last).map(at).collect();
        let slot = if closed { 2 } else { k - first };
        if k == i
            && run.windows(3).all(|w| flat(w[0], w[1], w[2]))
            && let Some(tip) = fold(at(i + n - 1), at(i), at(i + 1))
        {
            return tip;
        }
        let chord = || Frame::new(at(i + 1) - at(i + n - 1), 0.0).or_else(|| Frame::new(at(i + 1) - at(i), 0.0));
        let base = kappa_frame(&run, slot).or_else(chord).unwrap_or(Frame { tangent: Vec2::ZERO, curvature: 0.0 });
        arcs[i].map_or(base, |arc| arc.blend(base, at(k), share(i, &arc)))
    };
    (0..n).map(|k| frame(k, if closed { k } else { k.clamp(1, n - 2) })).collect()
}

/// The frame at anchor `slot` of the open kappa-curve through a `run` of three to five anchors: one quadratic
/// Bezier per inner anchor, with its curvature's peak on the anchor. `None` when the curve gives none (coincident
/// anchors).
fn kappa_frame(run: &[Point], slot: usize) -> Option<Frame> {
    const STEPS: usize = 100;
    let (first, last) = (run.first()?.to_vec2(), run.last()?.to_vec2());
    let anchors: Vec<Vec2> = run.get(1..run.len() - 1)?.iter().map(|p| p.to_vec2()).collect();
    let m = anchors.len();
    // The quadratics' middle control points, and where each joint lies between two of them.
    let mut mid = anchors.clone();
    let mut split = vec![0.5; m.checked_sub(1)?];
    let joint = |mid: &[Vec2], split: &[f64], i: usize| match i {
        0 => first,
        i if i == m => last,
        i => mid[i - 1].lerp(mid[i], split[i - 1]),
    };
    let mut peaks = vec![0.5; m];
    // Each joint's share of a step and its last change: near a sharp fold a full step overshoots for ever, and an
    // unsettled curve would flicker while an anchor is dragged.
    let mut pace = vec![(0.7, 0.0); m - 1];
    for step in 0..STEPS {
        for (i, t) in peaks.iter_mut().enumerate() {
            *t = peak(joint(&mid, &split, i), anchors[i], joint(&mid, &split, i + 1));
        }
        // Each quadratic passes through its anchor at the peak: a tridiagonal system, solved top down.
        let mut upper = vec![0.0; m];
        for i in 0..m {
            let t = peaks[i];
            let (before, after) = ((1.0 - t) * (1.0 - t), t * t);
            let (mut below, mut on, mut above, mut rhs) = (0.0, 2.0 * t * (1.0 - t), 0.0, anchors[i]);
            if i == 0 {
                rhs -= first * before;
            } else {
                below = before * (1.0 - split[i - 1]);
                on += before * split[i - 1];
            }
            if i + 1 == m {
                rhs -= last * after;
            } else {
                on += after * (1.0 - split[i]);
                above = after * split[i];
            }
            if i > 0 {
                on -= below * upper[i - 1];
                rhs -= mid[i - 1] * below;
            }
            upper[i] = above / on;
            mid[i] = rhs / on;
        }
        for i in (0..m - 1).rev() {
            let next = mid[i + 1];
            mid[i] -= next * upper[i];
        }
        // The published curve weighs the joint by the square root of the two triangles' areas; the cube root is what
        // the curves this follows show.
        let next: Vec<f64> = (0..m - 1)
            .map(|i| {
                let leg = mid[i + 1] - mid[i];
                let before = (mid[i] - joint(&mid, &split, i)).cross(leg).abs().cbrt();
                let after = leg.cross(joint(&mid, &split, i + 2) - mid[i + 1]).abs().cbrt();
                if before + after > 0.0 { before / (before + after) } else { 0.5 }
            })
            .collect();
        let settled = step > 0 && next.iter().zip(&split).all(|(a, b)| (a - b).abs() < 1e-7);
        for ((at, to), (rate, last)) in split.iter_mut().zip(next).zip(&mut pace) {
            let change: f64 = to - *at;
            *rate = if change * *last < 0.0 { f64::max(*rate * 0.6, 0.02) } else { f64::min(*rate * 1.05, 1.0) };
            *last = change;
            *at += change * *rate;
        }
        if settled {
            break;
        }
    }
    let i = slot.clamp(1, m) - 1;
    let (a, b) = (mid[i] - joint(&mid, &split, i), joint(&mid, &split, i + 1) - mid[i]);
    let t = match slot {
        0 => 0.0,
        s if s > m => 1.0,
        _ => peak(joint(&mid, &split, i), anchors[i], joint(&mid, &split, i + 1)),
    };
    let along = a.lerp(b, t);
    Frame::new(along, 0.5 * a.cross(b) / along.hypot().powi(3))
}

/// The parameter where the quadratic from `start` through `anchor` to `end` has its greatest curvature on `anchor`
/// (the published condition, a cubic with one root in 0..=1).
fn peak(start: Vec2, anchor: Vec2, end: Vec2) -> f64 {
    let (chord, back) = (end - start, start - anchor);
    let (c2, c1, c0) = (3.0 * chord.dot(back), (start * 3.0 - anchor * 2.0 - end).dot(back), -back.hypot2());
    let c3 = chord.hypot2();
    // Newton's steps, halving the range where one leaves it.
    let (mut low, mut high, mut t) = (0.0, 1.0, 0.5);
    for _ in 0..48 {
        let value = ((c3 * t + c2) * t + c1) * t + c0;
        if value < 0.0 {
            low = t;
        } else {
            high = t;
        }
        let next = t - value / ((3.0 * c3 * t + 2.0 * c2) * t + c1);
        let next = if next > low && next < high { next } else { 0.5 * (low + high) };
        let settled = (next - t).abs() < 1e-12;
        t = next;
        if settled {
            break;
        }
    }
    t.clamp(1e-3, 1.0 - 1e-3)
}

/// The two handle lengths of the cubic over `chord` that has the tangents and curvatures of `start` and `end`.
///
/// Up to three cubics have them, or none, so the lengths are the least-squares solution near an even curve's: that
/// changes steadily while an anchor is dragged. The constants are fitted to the curves this follows.
fn segment_lengths(chord: Vec2, start: Frame, end: Frame) -> (f64, f64) {
    /// The longest handle, in chords.
    const LONGEST: f64 = 0.55;
    /// How much the lengths keep to the even curve's.
    const PULL: f64 = 5e-3;
    /// Shortens the steps, so they do not leap from one solution to another.
    const DAMPING: f64 = 1.0;
    let length = chord.hypot();
    if !(length > 0.0 && length.is_finite()) {
        return (0.0, 0.0);
    }
    // In chords, handles a and b satisfy n0 a² = s0 - b s2 and n1 b² = s1 - a s2.
    // (An infinite curvature stays finite here; `alone` below then leaves its end no handle at all.)
    let bend = |k: f64| (1.5 * k * length).clamp(-1e12, 1e12);
    let (n0, n1) = (bend(start.curvature), bend(end.curvature));
    let (s0, s1, s2) = (start.tangent.cross(chord) / length, chord.cross(end.tangent) / length, start.tangent.cross(end.tangent));

    // The even curve: two thirds of the way to where the tangents meet, shorter at the end that turns less.
    let (turn0, turn1) = (s0.abs(), s1.abs());
    let turn = (turn0 + turn1).max(1e-9);
    let ratio = (turn0.min(turn1) / turn0.max(turn1).max(1e-9)).powf(0.466);
    let shorter = 0.949 * 2.0 * ratio / (1.0 + ratio * ratio);
    let first_turns_more = smooth((turn0 - turn1) / turn / 0.05 + 0.5);
    let meeting = |other: f64| (other / s2.abs().max(0.35 * turn)).min(1.0) * 2.0 / 3.0;
    let even0 = meeting(turn1) * lerp(shorter, 1.0, first_turns_more);
    let even1 = meeting(turn0) * lerp(1.0, shorter, first_turns_more);

    // An end that runs straight along its chord, as after anchors in a row, keeps its curvature only if the other end
    // has no handle, which is a kink. Its curvature gives way instead, and the even handles are a third of the chord.
    let straight = |turn: f64, n: f64| 1.0 - smooth((turn + n.abs()) / 0.05);
    let (straight0, straight1) = (straight(turn0, n0), straight(turn1, n1));
    let either = straight0.max(straight1);
    let (even0, even1) = (lerp(even0, 1.0 / 3.0, either), lerp(even1, 1.0 / 3.0, either));

    // Damped Gauss-Newton steps.
    let (w0, w1) = ((1.0 - straight0) / (n0.abs() + 0.573), (1.0 - straight1) / (n1.abs() + 0.573));
    let (mut a, mut b) = (even0, even1);
    for _ in 0..100 {
        let (f0, f1) = (n0 * a * a - s0 + b * s2, n1 * b * b - s1 + a * s2);
        let (j0, j1) = (2.0 * n0 * a, 2.0 * n1 * b);
        let (g0, g1) = (w0 * j0 * f0 + w1 * s2 * f1 + PULL * (a - even0), w0 * s2 * f0 + w1 * j1 * f1 + PULL * (b - even1));
        let p = w0 * j0 * j0 + w1 * s2 * s2 + PULL + DAMPING;
        let q = (w0 * j0 + w1 * j1) * s2;
        let r = w0 * s2 * s2 + w1 * j1 * j1 + PULL + DAMPING;
        let det = p * r - q * q;
        let (da, db) = ((r * g0 - q * g1) / det, (p * g1 - q * g0) / det);
        if !(da.is_finite() && db.is_finite()) {
            return (0.0, 0.0);
        }
        (a, b) = ((a - da).clamp(0.0, LONGEST), (b - db).clamp(0.0, LONGEST));
        if da.abs().max(db.abs()) < 1e-9 {
            break;
        }
    }

    // No handle is longer than it would be if the other end had none; an end that bends against its chord has no such
    // length, and twice that of the opposite bend fits.
    let alone = |s: f64, n: f64, k: f64| {
        let reach = ((s.abs() + 1e-4) / n.abs().max(1e-12)).sqrt() * if s * n < 0.0 { 2.0 } else { 1.0 };
        if k.is_finite() { reach } else { 0.0 }
    };
    (a.min(alone(s0, n0, start.curvature)) * length, b.min(alone(s1, n1, end.curvature)) * length)
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// 0 up to 0, 1 from 1, smooth between.
fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
