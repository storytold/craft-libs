//! A small geometric recogniser for Ink to Shape: whether a hand-drawn stroke is a straight line,
//! a rectangle (or square), an ellipse (or circle), a triangle or another polygon of up to eight
//! corners, or an arrow.
//!
//! The fit is our own: an open stroke is a line when it stays close to the chord between its ends;
//! a closed one is an ellipse when its points sit on the ellipse inscribed in its bounds (low RMS
//! of the normalised radius and a full perimeter traversal), else a polygon from its corners (the closed path simplified with
//! Ramer–Douglas–Peucker, near-straight and crowded corners merged) when that polygon stays close
//! to every point. An arrow is a line-like shaft plus a head of two barbs drawn in the same stroke
//! (shaft first or head first). Anything else (scribbles, curves, letters) stays ink.
//!
//! Ported from WordCraft, `crates/engine/src/cmd/ink_shape.rs` at commit `4ca58d67e1e8` ("Draw:
//! Lasso Select, Add Pen, Ink to Shape and Ink Replay (#395) (#408)"), extended there by
//! `666b9afc5a0e` (#1520) and `1f0aeb4626f9` (#1778), and carried into GridCraft by its Ink to
//! Shape PR; same MIT OR Apache-2.0 licences. The recogniser is unchanged, so the copies stay in
//! step. A caller maps [`InkShape`] onto its own document's shape kinds. Nothing here reaches the
//! network or reads a file.

/// The most retained points the recogniser looks at (same bound as WordCraft's freeform ink): a
/// longer stroke is not classified at all, rather than from a prefix of its points. Non-finite
/// samples and consecutive repeats are skipped before this count, though every input sample is
/// still examined.
const MAX_POINTS: usize = 4_000;

/// A shape recognised in a stroke, in 96 dpi sheet points (the unit [`recognise`] takes).
///
/// A [`crate::stroke::Stroke`] stores centimetres: convert its points with
/// [`crate::stroke::cm_to_px`] before [`recognise`], and map these coordinates back with
/// [`crate::stroke::px_to_cm`].
#[derive(Clone, Debug, PartialEq)]
pub enum InkShape {
    /// A straight line from `a` to `b`.
    Line { a: [f32; 2], b: [f32; 2] },
    /// A straight arrow from the tail `a` to the tip `b`; the heads are the `head_at_*` flags
    /// (recognised strokes have one, at `b`).
    Arrow { a: [f32; 2], b: [f32; 2], head_at_end: bool, head_at_start: bool },
    /// An upright rectangle: top-left and size (equal sides when drawn nearly square).
    Rectangle { x: f32, y: f32, w: f32, h: f32 },
    /// An upright ellipse in this box (a circle when drawn nearly round).
    Ellipse { x: f32, y: f32, w: f32, h: f32 },
    /// A closed polygon through its 3–8 corners (a triangle has three).
    Polygon(Vec<[f32; 2]>),
}

impl InkShape {
    /// What it is, for messages and command results.
    pub fn name(&self) -> &'static str {
        match self {
            InkShape::Line { .. } => "line",
            InkShape::Arrow { .. } => "arrow",
            InkShape::Rectangle { w, h, .. } if w == h => "square",
            InkShape::Rectangle { .. } => "rectangle",
            InkShape::Ellipse { w, h, .. } if w == h => "circle",
            InkShape::Ellipse { .. } => "ellipse",
            InkShape::Polygon(c) if c.len() == 3 => "triangle",
            InkShape::Polygon(_) => "polygon",
        }
    }

    /// Its bounds: left, top, width, height.
    pub fn bounds(&self) -> [f32; 4] {
        match self {
            InkShape::Rectangle { x, y, w, h } | InkShape::Ellipse { x, y, w, h } => [*x, *y, *w, *h],
            InkShape::Line { a, b } | InkShape::Arrow { a, b, .. } => bbox(&[*a, *b]),
            InkShape::Polygon(c) => bbox(c),
        }
    }
}

/// Smallest stroke (its longer side, 96 dpi sheet points) that is turned into a shape: a tap or
/// a tick stays ink.
const MIN_SIZE: f32 = 6.0;
/// Largest coordinate magnitude the recogniser accepts, in sheet points.
const MAX_COORD: f32 = 1e6;
/// Most corners a polygon may have.
pub const MAX_CORNERS: usize = 8;

/// The shape `pts` draws, if it is one.
///
/// `pts` are 96 dpi sheet points, the unit of [`InkShape`]: a stroke's longer side must reach
/// 6 points to be a shape. A [`crate::stroke::Stroke`] stores centimetres, so convert its points
/// with [`crate::stroke::cm_to_px`] before calling and map the result back with
/// [`crate::stroke::px_to_cm`]. Non-finite points are skipped; a finite point outside ±1e6 makes
/// the whole stroke unrecognisable rather than being dropped. The 4,000-point bound applies to the
/// retained points after non-finite samples and consecutive repeats are skipped, not to the length
/// of `pts`: every input sample is examined, so 4,000 is not a raw-input work bound.
pub fn recognise(pts: &[[f32; 2]]) -> Option<InkShape> {
    // Repeat-free points, within the coordinate range. A stroke above the point bound stays ink:
    // classifying the points that fitted would read a prefix that may have closed on itself
    // halfway.
    let mut p: Vec<[f32; 2]> = Vec::with_capacity(pts.len().min(MAX_POINTS + 1));
    for q in pts {
        let [x, y] = *q;
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        if x.abs() >= MAX_COORD || y.abs() >= MAX_COORD {
            return None;
        }
        if p.last() != Some(q) {
            p.push(*q);
        }
        if p.len() > MAX_POINTS {
            return None;
        }
    }
    let (first, last) = (*p.first()?, *p.last()?);
    if p.len() < 2 {
        return None;
    }
    let [x0, y0, w, h] = bbox(&p);
    let size = w.max(h);
    let diag = w.hypot(h);
    if size < MIN_SIZE {
        return None;
    }
    let length: f32 = p.windows(2).map(|s| s.first().zip(s.get(1)).map_or(0.0, |(a, b)| dist(*a, *b))).sum();
    let gap = dist(first, last);
    // An arrow: a shaft and a head with both barbs, drawn in one stroke (either end first). It is
    // tried before a line because a short arrow's barbs barely leave the chord.
    if let Some(arrow) = arrow(&p).or_else(|| arrow(&p.iter().rev().copied().collect::<Vec<_>>())) {
        return Some(arrow);
    }
    // A line: the stroke barely leaves the chord between its ends and doesn't double back.
    if gap > 0.85 * length && gap >= MIN_SIZE && progresses(&p, first, last) {
        let off = p.iter().map(|q| seg_distance(first, last, *q)).fold(0.0, f32::max);
        if off <= (0.06 * gap).max(1.5) {
            return Some(InkShape::Line { a: first, b: last });
        }
    }
    // Other shapes are closed: the stroke ends near where it began and goes around.
    if gap > 0.2 * size || length < 2.0 * size {
        return None;
    }
    // A long thin ellipse hugs the same box as a long thin rectangle and is below the ellipse
    // aspect gate below, so decide it from its low RMS before the rectangle fast path claims the
    // box. A rectangle's corners sit far off the inscribed ellipse and cannot pass this.
    let (bounds_rms, bounds_spike) = ellipse_fit(&p, x0, y0, w, h);
    if w.min(h) <= 0.1 * diag && bounds_rms < 0.03 && !bounds_spike && perimeter_traversal(&p, x0, y0, w, h) {
        let (x, y, w, h) = snap_square(x0, y0, w, h);
        return Some(InkShape::Ellipse { x, y, w, h });
    }
    // A long thin rectangle whose short side is below the diagonal's RDP tolerance loses its
    // short-side corners before the polygon test sees them. The bounds are the candidate: the
    // stroke must go around all four sides of its box.
    if w.min(h) <= 0.1 * diag
        && bounds_rms >= 0.06
        && let Some((x, y, w, h)) = thin_rectangle(&p, [x0, y0, w, h])
    {
        return Some(InkShape::Rectangle { x, y, w, h });
    }
    // Polygon: the corners of the closed path, if the stroke follows their straight sides. This
    // test comes before the ellipse one because a polygon's vertices lie on the inscribed ellipse
    // (an octagon's do exactly), so fitting the points alone would call a drawn polygon a circle.
    let corners = corners(&p, diag);
    // Gate the expensive fit on the simplified corner count: a 4,000-point scribble would otherwise
    // scan millions of segment distances before the eight-corner limit rejects it.
    let fits = corners.len() >= 3 && corners.len() <= MAX_CORNERS && p.iter().all(|q| polygon_distance(&corners, *q) <= 0.08 * diag);
    // A rectangular candidate must pass the outline segment and lap checks too: a displaced
    // midpoint or a long retrace hides inside the polygon fit even though every sample is near a
    // side. Check the fitted quad itself at any orientation; `upright` and the axis-aligned box
    // decide whether a valid fit can return the axis-aligned Rectangle or stays a Polygon.
    let thin_rect = corners.len() == 4 && (upright(&corners) || rectangular(&corners));
    let (fitted_clean, box_clean) = if thin_rect {
        let [x, y, w, h] = bbox(&corners);
        let sides: Vec<f32> = (0..4).map(|i| dist(corners[i], corners[(i + 1) % 4])).collect();
        let min_side = sides.iter().copied().fold(f32::INFINITY, f32::min);
        let max_side = sides.iter().copied().fold(0.0f32, f32::max);
        let fitted = fitted_quad_clean(&p, &corners, (0.25 * min_side).max(1.5));
        if w.min(h) <= 0.1 * w.hypot(h) || min_side * 10.0 <= max_side {
            let tol_box = (0.25 * w.min(h)).max(1.5);
            let ring = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
            let boxed = upright(&corners)
                && p.iter().all(|q| polygon_distance(&ring, *q) <= tol_box)
                && p.windows(2).all(|pair| segment_within_box(pair[0], pair[1], [x, y, w, h], tol_box))
                && perimeter_covered(&p, &ring, tol_box);
            (fitted, boxed)
        } else {
            (fitted, true)
        }
    } else {
        (true, true)
    };
    // Every polygon return must pass the lap check: a stroke that retraces a side and comes back
    // lies on the fitted sides and covers every corner, but makes no net progress around the ring.
    // Its sides are walked once; a clean outline makes one lap and a small pen reversal stays
    // inside the allowance.
    let lap_tol = (0..corners.len()).map(|i| dist(corners[i], corners[(i + 1) % corners.len()])).fold(f32::INFINITY, f32::min);
    let lap_clean = corners.len() >= 3 && perimeter_covered(&p, &corners, (0.25 * lap_tol).max(1.5));
    let polygonal = fits && is_proper_ring(&corners) && straight_sides(&p, &corners);
    if polygonal {
        if !fitted_clean || !lap_clean {
            return None;
        }
        if corners.len() == 4 && upright(&corners) && box_clean {
            let [x, y, w, h] = bbox(&corners);
            let (x, y, w, h) = snap_square(x, y, w, h);
            return Some(InkShape::Rectangle { x, y, w, h });
        }
        if corners.len() <= MAX_CORNERS {
            return Some(InkShape::Polygon(corners));
        }
    }
    // Ellipse: the points sit on the ellipse inscribed in their bounds.
    let (ellipse_rms, ellipse_spike) = ellipse_fit(&p, x0, y0, w, h);
    if ellipse_rms < 0.06 && !ellipse_spike && perimeter_traversal(&p, x0, y0, w, h) {
        let (x, y, w, h) = snap_square(x0, y0, w, h);
        return Some(InkShape::Ellipse { x, y, w, h });
    }
    if fits && is_proper_ring(&corners) && corners.len() <= MAX_CORNERS && fitted_clean && lap_clean {
        return Some(InkShape::Polygon(corners));
    }
    // A wobbly round stroke is still an ellipse.
    (ellipse_rms < 0.1 && !ellipse_spike && perimeter_traversal(&p, x0, y0, w, h)).then(|| {
        let (x, y, w, h) = snap_square(x0, y0, w, h);
        InkShape::Ellipse { x, y, w, h }
    })
}

/// Barb length limits, as a fraction of the shaft, and the angle each barb makes with the shaft
/// (degrees).
const BARB_LEN: (f32, f32) = (0.05, 0.5);
const BARB_ANGLE: (f32, f32) = (15.0, 75.0);

/// An arrow drawn shaft first: the shaft runs from the start to the tip (the point farthest from
/// the start) and stays near its chord like a line does; then the pen draws one barb, comes back
/// to the tip and draws the other. The barbs must leave the tip on opposite sides of the shaft at
/// similar angles and lengths. (A stroke drawn head first is tried reversed by the caller.)
fn arrow(p: &[[f32; 2]]) -> Option<InkShape> {
    let tail = *p.first()?;
    // The tip is a sample where the reach from the tail peaks: a barb leaves the tip into the
    // half-plane behind it (15 to 75 degrees off the shaft, at most half its length), so the tip
    // stays a peak even when the barb's return overshoots it by a point or two.
    //
    // Peaks separated only by a tiny dip belong to one excursion: a densely sampled return or a
    // shaft-jitter reversal. Group them so they cannot fill the fitting budget; each group keeps
    // its first and its farthest peak. A later real tip is the farthest peak of a shaft-jitter
    // group, while the peak before a near-tip return is the first peak of its own group.
    let mut peaks: Vec<(usize, f32, f32)> = Vec::new();
    let mut before = 0.0;
    let mut trough = f32::INFINITY;
    let mut last_peak: Option<(usize, f32)> = None;
    let mut reserved: Vec<(usize, f32, bool)> = Vec::new();
    let mut excursion = 0.0f32;
    for (i, q) in p.iter().enumerate() {
        let d = dist(tail, *q);
        if d >= before && p.get(i + 1).is_none_or(|after| d > dist(tail, *after)) {
            peaks.push((i, d, trough));
            trough = d;
            last_peak = Some((i, d));
        } else {
            trough = trough.min(d);
            // Each point that leaves the last peak's shaft line and heads back toward the tail
            // marks a transition into a barb: the previous peak is a tip candidate no matter how
            // the return jitters afterwards. The eight farthest transition peaks are kept below,
            // so a run of early shaft-jitter transitions cannot use up the reserved slots.
            if let Some((pi, pd)) = last_peak
                && reserved.last().is_none_or(|prev| prev.0 != pi)
            {
                let off = seg_distance(tail, p[pi], *q);
                // The deepest off-axis excursion so far separates a barb from shaft jitter: the
                // first point of a real barb is that depth, while return jitter after it is a
                // shallower off-line wobble near the tip even when it crosses the plain
                // shaft-jitter threshold.
                let deeper = excursion;
                excursion = excursion.max(off);
                let far_off = off > 0.03 * pd;
                let small_return = !far_off || (deeper > 0.0 && off <= 0.75 * deeper);
                if far_off || ((pd - d) > 0.02 * pd && off > 0.005 * pd) {
                    reserved.push((pi, pd, small_return));
                }
            }
        }
        before = d;
    }
    let reach = peaks.iter().map(|p| p.1).fold(0.0, f32::max);
    let dip_allow = 0.02 * reach;
    let mut candidates: Vec<(usize, f32)> = Vec::new();
    let mut group_first: Option<(usize, f32)> = None;
    let mut group_best: [Option<(usize, f32)>; 2] = [None, None];
    let mut previous = f32::INFINITY;
    for &(i, d, min_between) in &peaks {
        if group_first.is_some() && previous - min_between > dip_allow {
            add_group_peaks(&mut candidates, group_first, group_best);
            group_first = None;
            group_best = [None, None];
        }
        if group_first.is_none() {
            group_first = Some((i, d));
        }
        if group_best[0].is_none_or(|best| d > best.1) {
            group_best[1] = group_best[0];
            group_best[0] = Some((i, d));
        } else if group_best[1].is_none_or(|best| d > best.1) {
            group_best[1] = Some((i, d));
        }
        previous = d;
    }
    add_group_peaks(&mut candidates, group_first, group_best);
    // Try the farthest peaks first: a farther sample can pass the shaft check yet leave only one
    // barb, and the earlier tip is then the real one. Shaft-to-barb transition peaks keep reserved
    // slots after the ranked candidates, so a shaft-jitter peak never outranks the real tip. The
    // whole fitting budget stays at 64 candidates.
    // A near-tip return transition (a small dip off the shaft line) belongs to the return the
    // previous transition began when its reach is within the grouping allowance; repeated return
    // jitter thus shares one reservation, while a shaft-jitter transition off the line stays a
    // separate tip candidate even when its reach is close to the actual tip.
    let mut transitions: Vec<(usize, f32)> = Vec::with_capacity(reserved.len());
    for (pi, pd, small_return) in reserved {
        if small_return && transitions.last().is_some_and(|last| (pd - last.1).abs() <= dip_allow) {
            continue;
        }
        transitions.push((pi, pd));
    }
    let mut reserved = transitions;
    candidates.sort_by(|a, b| b.1.total_cmp(&a.1));
    reserved.sort_by(|a, b| b.1.total_cmp(&a.1));
    reserved.truncate(8);
    let ranked_cap = 64usize.saturating_sub(reserved.len());
    let mut order: Vec<(usize, f32)> = Vec::with_capacity(64);
    for peak in candidates {
        if order.len() == ranked_cap {
            break;
        }
        order.push(peak);
    }
    for peak in reserved {
        if order.len() == 64 {
            break;
        }
        if !order.iter().any(|seen| seen.0 == peak.0) {
            order.push(peak);
        }
    }
    for &(ti, _) in &order {
        let tip = *p.get(ti)?;
        let shaft = dist(tail, tip);
        let straight = p.get(..=ti)?.iter().all(|q| seg_distance(tail, tip, *q) <= (0.06 * shaft).max(1.5));
        if shaft >= MIN_SIZE
            && straight
            && progresses(p.get(..=ti)?, tail, tip)
            && let Some(shape) = arrow_head(p, ti, tail, tip, shaft)
        {
            return Some(shape);
        }
    }
    None
}

/// Adds a group's first peak and its two farthest peaks to `candidates` without repeating the
/// first. Keeping two farthest peaks preserves both a later real tip and the plain tip before a
/// small return overshoot, even when shaft jitter begins the group.
fn add_group_peaks(candidates: &mut Vec<(usize, f32)>, first: Option<(usize, f32)>, best: [Option<(usize, f32)>; 2]) {
    let Some(first) = first else { return };
    candidates.push(first);
    for peak in best.into_iter().flatten() {
        if peak.0 != first.0 {
            candidates.push(peak);
        }
    }
}

/// Whether `points` keeps moving from `a` toward `b`: every sample's projection on the chord
/// stays within a small allowance of the furthest one reached. Pen jitter reverses by a point or
/// two; a stroke that doubles back does not.
fn progresses(points: &[[f32; 2]], a: [f32; 2], b: [f32; 2]) -> bool {
    let seg = dist(a, b);
    if seg <= 0.0 {
        return true;
    }
    let dir = [(b[0] - a[0]) / seg, (b[1] - a[1]) / seg];
    let tol = (0.03 * seg).max(1.5);
    let mut reach: f32 = 0.0;
    points.iter().all(|q| {
        let along = (q[0] - a[0]) * dir[0] + (q[1] - a[1]) * dir[1];
        reach = reach.max(along);
        along >= reach - tol
    })
}

/// The head of an arrow whose shaft ends at `tip` (index `ti`), or `None` when the barbs do not
/// fit the shaft. The caller tries every tip candidate in turn.
fn arrow_head(p: &[[f32; 2]], ti: usize, tail: [f32; 2], tip: [f32; 2], shaft: f32) -> Option<InkShape> {
    // The head: the stroke after the tip leaves it twice, once for each barb.
    let head = p.get(ti..)?;
    let reach = head.iter().map(|q| dist(tip, *q)).fold(0.0, f32::max);
    let mut barbs: Vec<(f32, [f32; 2])> = Vec::new();
    let mut paths: Vec<Vec<[f32; 2]>> = Vec::new();
    let (mut out, mut gap) = (false, f32::INFINITY);
    let mut between: Vec<[f32; 2]> = Vec::new();
    // The near-tip path the pen takes after the second barb's return closes; it is checked like
    // the one between the barbs.
    let mut trailing: Vec<[f32; 2]> = Vec::new();
    // The point that closes an excursion is where the barb's return leg ends; keep it with the
    // path so the outgoing leg and the return can be fitted separately.
    // A sparse return can overshoot the tip by a point or two; count that as the return too, or
    // the two barbs merge into one.
    let return_near = (0.25 * reach).max(0.03 * shaft);
    for q in head {
        let d = dist(tip, *q);
        if d > return_near {
            if !out {
                if barbs.len() == 2 {
                    return None;
                }
                barbs.push((d, *q));
                paths.push(Vec::new());
                out = true;
            } else if let Some(b) = barbs.last_mut().filter(|b| d >= b.0) {
                *b = (d, *q);
            }
            if let Some(path) = paths.last_mut() {
                path.push(*q);
            }
        } else {
            if out {
                if let Some(path) = paths.last_mut() {
                    path.push(*q);
                }
            } else if barbs.len() == 1 {
                between.push(*q);
            } else if barbs.len() == 2 {
                trailing.push(*q);
            }
            out = false;
            if barbs.len() == 1 {
                gap = gap.min(d);
            }
        }
    }
    let &[(l1, b1), (l2, b2)] = barbs.as_slice() else { return None };
    // The near-tip path between the barbs returns to the tip without a large detour, and so must
    // the near-tip path after the second barb closes.
    for (path, near) in paths.iter().zip([between.as_slice(), trailing.as_slice()]) {
        let Some(&closing) = path.last() else { continue };
        if near_tip_detour(tail, tip, shaft, return_near, closing, path, near) {
            return None;
        }
    }
    // A barb is two straight legs: out from the tip to its farthest point, then back toward the
    // tip. Fitting the whole excursion against the outgoing segment would reject a straight
    // return that passes the tip by a point or two, so fit each leg against its own segment.
    for ((len, end), path) in barbs.iter().zip(&paths) {
        let split = path.iter().enumerate().max_by(|(_, a), (_, b)| dist(tip, **a).total_cmp(&dist(tip, **b))).map_or(0, |(i, _)| i);
        let back_to = path.last().copied()?;
        // The last barb may end at its farthest point (the pen lifts there), but a return that
        // starts back toward the tip must actually get there; a hook after the barb does not.
        // Each leg must also keep moving along its own direction: a retrace on the outgoing leg
        // stays on the fitted segment but is not a straight barb.
        if (split + 1 < path.len() && dist(tip, back_to) > return_near)
            || !progresses(path.get(..=split)?, tip, *end)
            || !progresses(path.get(split..)?, *end, back_to)
            || path.get(..=split)?.iter().any(|q| seg_distance(tip, *end, *q) > 0.2 * len)
            || path.get(split..)?.iter().any(|q| seg_distance(*end, back_to, *q) > 0.2 * len)
        {
            return None;
        }
    }
    // The pen returns to the tip between the barbs.
    if gap > 0.35 * l1.min(l2) {
        return None;
    }
    // Each barb as a vector from the tip, against the direction back along the shaft.
    let back = [tail[0] - tip[0], tail[1] - tip[1]];
    let angle_side = |e: [f32; 2], len: f32| {
        let u = [e[0] - tip[0], e[1] - tip[1]];
        let angle = ((back[0] * u[0] + back[1] * u[1]) / (shaft * len)).clamp(-1.0, 1.0).acos().to_degrees();
        (angle, back[0] * u[1] - back[1] * u[0])
    };
    let ((a1, s1), (a2, s2)) = (angle_side(b1, l1), angle_side(b2, l2));
    let ok = |l: f32, a: f32| (BARB_LEN.0 * shaft..=BARB_LEN.1 * shaft).contains(&l) && (BARB_ANGLE.0..=BARB_ANGLE.1).contains(&a);
    let similar = l1.max(l2) <= 2.5 * l1.min(l2) && (a1 - a2).abs() <= 35.0;
    (ok(l1, a1) && ok(l2, a2) && s1 * s2 < 0.0 && similar).then_some(InkShape::Arrow { a: tail, b: tip, head_at_end: true, head_at_start: false })
}

/// Whether the near-tip path `near` that leaves `closing` (the last point of `path`, one barb's
/// return leg) turns back along the shaft by more than the return zone.
///
/// Straight travel from a tip overshoot into a barb is fine even across a long step, while a
/// detour that turns back along the shaft by more than the return zone is not. The swing is
/// measured between turning points: the run that ends at the first turning point is the approach
/// from the closing point, which may cross the tip, so it is not charged against the return zone.
fn near_tip_detour(tail: [f32; 2], tip: [f32; 2], shaft: f32, return_near: f32, closing: [f32; 2], path: &[[f32; 2]], near: &[[f32; 2]]) -> bool {
    let dir = [(tip[0] - tail[0]) / shaft, (tip[1] - tail[1]) / shaft];
    let along = |q: [f32; 2]| (q[0] - tip[0]) * dir[0] + (q[1] - tip[1]) * dir[1];
    let hysteresis = (0.01 * shaft).max(0.5);
    let allow = 1.5 * return_near;
    // The closing point turns the path only when the first leg runs against the direction the
    // path arrived in: a return leg that overshoots the tip arrives moving forward, so a leg that
    // keeps moving forward is a straight continuation across the tip, while one that leaves
    // backward turned at the closing point.
    let arrived: i8 = path.windows(2).last().map_or(0, |pair| {
        let step = along(closing) - along(pair[0]);
        if step.abs() <= hysteresis {
            0
        } else if step > 0.0 {
            1
        } else {
            -1
        }
    });
    let mut run_start = along(closing);
    let mut extreme = run_start;
    let mut run_direction = 0i8;
    let mut saw_reversal = false;
    for q in near {
        let current = along(*q);
        if run_direction == 0 {
            let displacement = current - run_start;
            if displacement.abs() > hysteresis {
                run_direction = if displacement > 0.0 { 1 } else { -1 };
                extreme = current;
            }
        } else if (run_direction > 0 && current > extreme) || (run_direction < 0 && current < extreme) {
            extreme = current;
        } else {
            let rewind = if run_direction > 0 { extreme - current } else { current - extreme };
            if rewind > hysteresis {
                let closed_turn = !saw_reversal && arrived != 0 && run_direction == -arrived;
                if (saw_reversal || closed_turn) && (extreme - run_start).abs() > allow {
                    return true;
                }
                saw_reversal = true;
                run_start = extreme;
                run_direction = -run_direction;
                extreme = current;
            }
        }
    }
    saw_reversal && (extreme - run_start).abs() > allow
}

/// Left, top, width and height of `pts` (zero for none).
fn bbox(pts: &[[f32; 2]]) -> [f32; 4] {
    let Some(f) = pts.first() else { return [0.0; 4] };
    let (mut x0, mut y0, mut x1, mut y1) = (f[0], f[1], f[0], f[1]);
    for [x, y] in pts {
        (x0, y0, x1, y1) = (x0.min(*x), y0.min(*y), x1.max(*x), y1.max(*y));
    }
    [x0, y0, x1 - x0, y1 - y0]
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

/// Distance from `p` to the segment `a`–`b`.
fn seg_distance(a: [f32; 2], b: [f32; 2], p: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    dist([a[0] + t * dx, a[1] + t * dy], p)
}

/// Distance from `p` to the closed polygon through `c`.
fn polygon_distance(c: &[[f32; 2]], p: [f32; 2]) -> f32 {
    let n = c.len();
    (0..n).filter_map(|i| Some(seg_distance(*c.get(i)?, *c.get((i + 1) % n)?, p))).fold(f32::INFINITY, f32::min)
}

/// How far the points stray from the ellipse inscribed in the `w` × `h` box at (`x0`, `y0`): the
/// RMS of each point's normalised radius minus one (0 on the ellipse), over the points and the
/// midpoints of the segments between them, so a sparse straight-sided figure cannot pass as an
/// ellipse on its corners alone. Also whether any sample or closest approach on a segment strays
/// more than a quarter of the radius from the ellipse: a spur of one or several samples that the
/// RMS can average away in a densely sampled outline. Ordinary hand wobble stays well below that
/// bound.
fn ellipse_fit(p: &[[f32; 2]], x0: f32, y0: f32, w: f32, h: f32) -> (f32, bool) {
    let (rx, ry) = (w / 2.0, h / 2.0);
    if rx <= 0.0 || ry <= 0.0 || p.is_empty() {
        return (f32::INFINITY, false);
    }
    let (cx, cy) = (x0 + rx, y0 + ry);
    let deviation = |[x, y]: [f32; 2]| (((x - cx) / rx).hypot((y - cy) / ry) - 1.0).abs();
    let (mut sum, mut far) = (0.0f32, false);
    for q in p {
        let d = deviation(*q);
        sum += d * d;
        far |= d > 0.25;
    }
    let mut count = p.len();
    for pair in p.windows(2) {
        let midpoint_deviation = deviation([(pair[0][0] + pair[1][0]) / 2.0, (pair[0][1] + pair[1][1]) / 2.0]);
        sum += midpoint_deviation * midpoint_deviation;
        far |= midpoint_deviation > 0.25;
        // A straight segment is linear in normalised coordinates, so its closest approach to the
        // centre can fall between the midpoint and an endpoint.
        let a = [(pair[0][0] - cx) / rx, (pair[0][1] - cy) / ry];
        let b = [(pair[1][0] - cx) / rx, (pair[1][1] - cy) / ry];
        let delta = [b[0] - a[0], b[1] - a[1]];
        let len2 = delta[0] * delta[0] + delta[1] * delta[1];
        let t = if len2 > 0.0 { (-(a[0] * delta[0] + a[1] * delta[1]) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let min_radius = (a[0] + t * delta[0]).hypot(a[1] + t * delta[1]);
        far |= (min_radius - 1.0).abs() > 0.25;
        count += 1;
    }
    ((sum / count as f32).sqrt(), far)
}

/// How far a point may stray from a polygon side, as a fraction of that side's length, for the
/// stroke to count as straight-sided. A circle simplified into the same number of corners bulges
/// from each side by at least a tenth of its length, whatever the sampling.
const SIDE_STRAIGHTNESS: f32 = 0.05;

/// Whether any two non-adjacent edges of the closed ring through `corners` cross: a self-crossing
/// ring encloses area but is not a single polygon.
fn self_intersecting(corners: &[[f32; 2]]) -> bool {
    let n = corners.len();
    if n < 4 {
        return false;
    }
    for i in 0..n {
        let a = corners[i];
        let b = corners[(i + 1) % n];
        for j in (i + 2)..n {
            if j == i || (j + 1) % n == i {
                continue;
            }
            let c = corners[j];
            let d = corners[(j + 1) % n];
            // Adjacent edges share a vertex: skip.
            if (j + 1) % n == i || i == j {
                continue;
            }
            if segments_cross(a, b, c, d) {
                return true;
            }
        }
    }
    false
}

/// Whether the open segments a-b and c-d cross in their interiors.
fn segments_cross(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> bool {
    // The cross product is a difference of two products of coordinates: at 1e6-point coordinates
    // those products exceed an f32 ulp, and a small non-zero orientation rounds to zero, which
    // the contact test below reads as a vertex sitting on the edge. Widen before subtracting and
    // multiplying, and keep the sign test in f64 too.
    let cross = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| {
        let (px, py) = (f64::from(p[0]), f64::from(p[1]));
        let (qx, qy) = (f64::from(q[0]), f64::from(q[1]));
        let (rx, ry) = (f64::from(r[0]), f64::from(r[1]));
        (qx - px) * (ry - py) - (qy - py) * (rx - px)
    };
    let on =
        |p: [f32; 2], q: [f32; 2], r: [f32; 2]| r[0] >= p[0].min(q[0]) && r[0] <= p[0].max(q[0]) && r[1] >= p[1].min(q[1]) && r[1] <= p[1].max(q[1]);
    let (o1, o2, o3, o4) = (cross(a, b, c), cross(a, b, d), cross(c, d, a), cross(c, d, b));
    if (o1 > 0.0) != (o2 > 0.0) && (o3 > 0.0) != (o4 > 0.0) {
        return true;
    }
    // A vertex that lies on a non-adjacent edge is contact, not a clean ring.
    (o1 == 0.0 && on(a, b, c)) || (o2 == 0.0 && on(a, b, d)) || (o3 == 0.0 && on(c, d, a)) || (o4 == 0.0 && on(c, d, b))
}

/// Whether `corners` is a proper ring: at least three distinct corners, no repeated corner, no
/// zero-length side, and an area it encloses. A stroke that retraces an L returns corners that
/// repeat a point and enclose nothing, which no polygon should report.
fn is_proper_ring(corners: &[[f32; 2]]) -> bool {
    let n = corners.len();
    if n < 3 {
        return false;
    }
    if (0..n).any(|i| corners.get((i + 1) % n) == corners.get(i)) {
        return false;
    }
    if (0..n).any(|i| (i + 1..n).any(|j| corners.get(i) == corners.get(j))) {
        return false;
    }
    polygon_area(corners) > 0.0 && !self_intersecting(corners)
}

/// The area the closed path through `p` encloses (shoelace, absolute). Vertices are widened to
/// `f64` before subtracting the first vertex, so a small shape far from the origin keeps its area
/// instead of cancelling.
fn polygon_area(p: &[[f32; 2]]) -> f32 {
    let n = p.len();
    if n < 3 {
        return 0.0;
    }
    let origin = p[0];
    let twice: f64 = (1..n - 1)
        .map(|i| {
            let (a, b) = (p[i], p[i + 1]);
            let (ax, ay) = (f64::from(a[0]) - f64::from(origin[0]), f64::from(a[1]) - f64::from(origin[1]));
            let (bx, by) = (f64::from(b[0]) - f64::from(origin[0]), f64::from(b[1]) - f64::from(origin[1]));
            ax * by - bx * ay
        })
        .sum();
    (twice.abs() / 2.0) as f32
}

/// Whether the stroke follows every side of `corners` straight: each point lies within
/// [`SIDE_STRAIGHTNESS`] of a side's length from that side, or within a point and a half of it
/// when the side is too short for a fraction of its length to clear a hand's wobble.
fn straight_sides(p: &[[f32; 2]], corners: &[[f32; 2]]) -> bool {
    let n = corners.len();
    if n < 3 {
        return false;
    }
    let narrow_rect = n == 4 && (upright(corners) || rectangular(corners)) && {
        let sides: Vec<f32> = (0..n).map(|i| dist(corners[i], corners[(i + 1) % n])).collect();
        let min = sides.iter().copied().fold(f32::INFINITY, f32::min);
        let max = sides.iter().copied().fold(0.0f32, f32::max);
        min * 10.0 <= max
    };
    p.iter().all(|q| {
        (0..n)
            .filter_map(|i| {
                let (a, b) = (corners.get(i).copied()?, corners.get((i + 1) % n).copied()?);
                let len = dist(a, b);
                let tol = if narrow_rect { (SIDE_STRAIGHTNESS * len).max(1.5) } else { SIDE_STRAIGHTNESS * len };
                Some(seg_distance(a, b, *q) <= tol)
            })
            .any(|on_side| on_side)
    })
}

/// A box drawn nearly square made square (same centre).
fn snap_square(x: f32, y: f32, w: f32, h: f32) -> (f32, f32, f32, f32) {
    if (w - h).abs() <= 0.12 * w.max(h) {
        let s = (w + h) / 2.0;
        (x + (w - s) / 2.0, y + (h - s) / 2.0, s, s)
    } else {
        (x, y, w, h)
    }
}

/// The corners of the closed path through `p`: simplified with Ramer–Douglas–Peucker (split
/// at the point farthest from the start), then corners that barely turn or crowd a neighbour
/// merged away.
fn corners(p: &[[f32; 2]], diag: f32) -> Vec<[f32; 2]> {
    let mut eps = 0.05 * diag;
    let Some(&start) = p.first() else { return Vec::new() };
    let far = p.iter().enumerate().fold((0, 0.0), |best, (i, q)| if dist(start, *q) > best.1 { (i, dist(start, *q)) } else { best }).0;
    let (a, b) = p.split_at(far.min(p.len()));
    let mut ring = simplify_closed(a, b, start, eps);
    // A shape thinner than the coarse tolerance loses its short-side corners before the polygon
    // test can see them, and a stroke that starts mid-side can keep a triangle that drops sharp
    // turns on its outline. Halve the tolerance while fewer than three corners survive or a
    // three-corner candidate has dropped a sharp turn (with a sub-point floor): a rotated thin
    // rectangle's right angles are then preserved, while noise corners are removed by the merge.
    let span = eps.max(4.0);
    while eps > 0.01 && (ring.len() < 3 || (ring.len() == 3 && dropped_sharp_turn(p, &ring, span, 0.5 * eps))) {
        eps *= 0.5;
        ring = simplify_closed(a, b, start, eps);
    }
    // A hostile stroke can simplify to thousands of corners while a polygon has at most eight;
    // the merge below is quadratic, so a ring this large is not a shape. A dense drawn rectangle
    // simplifies to its four corners well under this bound.
    if ring.len() > 256 {
        return Vec::new();
    }
    // Merge until every corner turns sharply and none sits on top of the next.
    while ring.len() > 3 {
        let n = ring.len();
        let turn = |i: usize| -> f32 {
            let (Some(a), Some(b), Some(c)) = (ring.get((i + n - 1) % n), ring.get(i), ring.get((i + 1) % n)) else { return 0.0 };
            turning(*a, *b, *c)
        };
        let (i, t) = (0..n).map(|i| (i, turn(i))).fold((0, f32::INFINITY), |m, x| if x.1 < m.1 { x } else { m });
        let short = (0..n).find(|&j| ring.get(j).zip(ring.get((j + 1) % n)).is_some_and(|(a, b)| dist(*a, *b) < 0.1 * diag));
        if t < 30.0 {
            ring.remove(i);
        } else if let Some(j) = short {
            // A long thin rectangle's short side is not a crowded corner: its four right angles
            // are the shape, at any orientation, so a quadrilateral whose corners all turn
            // sharply (the barely-turning case above did not apply) keeps every one of them.
            if ring.len() == 4 && (upright(&ring) || rectangular(&ring)) {
                break;
            }
            // Of the two crowded corners keep the sharper.
            let k = if turn(j) < turn((j + 1) % n) { j } else { (j + 1) % n };
            ring.remove(k);
        } else {
            break;
        }
    }
    ring
}

/// Whether the stroke stays on and makes one lap around the quadrilateral through `corners`.
/// Checked against the fitted quadrilateral itself, not an axis-aligned box: a thin rectangle
/// rotated a degree or two does not follow its bounding box.
fn fitted_quad_clean(p: &[[f32; 2]], corners: &[[f32; 2]], tol: f32) -> bool {
    let Some(ring) = corners.first_chunk::<4>() else { return false };
    if !p.iter().all(|q| polygon_distance(ring, *q) <= tol) {
        return false;
    }
    p.windows(2).all(|pair| segment_within_quad(pair[0], pair[1], ring, tol)) && perimeter_covered(p, ring, tol)
}

/// Whether the straight segment from `q0` to `q1` stays within `tol` of the boundary of the convex
/// quadrilateral `ring`. Endpoints are checked separately, so only the part inside the quad needs
/// measuring: there the clearance is the minimum of the four signed distances to the edges, a
/// concave piecewise-linear function whose maximum lies at an end of the inside interval or where
/// two edge distances are equal.
fn segment_within_quad(q0: [f32; 2], q1: [f32; 2], ring: &[[f32; 2]; 4], tol: f32) -> bool {
    // Translate to the first corner in f64 before the shoelace sum: far-from-origin f32 products
    // cancel to zero even for a valid quadrilateral.
    let origin = ring[0];
    let mut twice_area = 0.0f64;
    for i in 0..4 {
        let (a, b) = (ring[i], ring[(i + 1) % 4]);
        let (ax, ay) = (f64::from(a[0]) - f64::from(origin[0]), f64::from(a[1]) - f64::from(origin[1]));
        let (bx, by) = (f64::from(b[0]) - f64::from(origin[0]), f64::from(b[1]) - f64::from(origin[1]));
        twice_area += ax * by - bx * ay;
    }
    if twice_area == 0.0 {
        return false;
    }
    let orient: f32 = if twice_area > 0.0 { 1.0 } else { -1.0 };
    let (dx, dy) = (q1[0] - q0[0], q1[1] - q0[1]);
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    let mut sides = [(0.0f32, 0.0f32); 4];
    for (i, side) in sides.iter_mut().enumerate() {
        let (a, b) = (ring[i], ring[(i + 1) % 4]);
        let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
        let len = ex.hypot(ey);
        if len <= 0.0 {
            return false;
        }
        let inv = orient / len;
        let slope = (ex * dy - ey * dx) * inv;
        let base = (ex * (q0[1] - a[1]) - ey * (q0[0] - a[0])) * inv;
        *side = (slope, base);
        if slope == 0.0 {
            if base < 0.0 {
                return true;
            }
        } else {
            let t = -base / slope;
            if slope > 0.0 {
                lo = lo.max(t);
            } else {
                hi = hi.min(t);
            }
        }
    }
    if lo > hi {
        // The whole segment is outside the quad, where distance to the outline equals distance to
        // the filled quad; that is convex along the segment, so its maximum is at an endpoint.
        return true;
    }
    let clearance = |t: f32| sides.iter().map(|(a, b)| a * t + b).fold(f32::INFINITY, f32::min);
    if clearance(lo).max(clearance(hi)) > tol {
        return false;
    }
    for i in 0..4 {
        for j in i + 1..4 {
            let ((ai, bi), (aj, bj)) = (sides[i], sides[j]);
            if ai != aj {
                let t = (bj - bi) / (ai - aj);
                if t > lo && t < hi && clearance(t) > tol {
                    return false;
                }
            }
        }
    }
    true
}

/// Whether the original stroke has a sharp turn that the simplified `ring` dropped by more than
/// `offset`: a rectangle corner can sit within the RDP tolerance of a triangle's chord while still
/// being a right angle the shape needs. The two arc-length windows advance monotonically, so the
/// scan is linear in the number of samples.
fn dropped_sharp_turn(p: &[[f32; 2]], ring: &[[f32; 2]], span: f32, offset: f32) -> bool {
    let n = p.len();
    if n < 3 {
        return false;
    }
    let mut arc: Vec<f32> = Vec::with_capacity(n);
    arc.push(0.0);
    for pair in p.windows(2) {
        arc.push(arc.last().copied().unwrap_or(0.0) + dist(pair[0], pair[1]));
    }
    let (mut before, mut after) = (0usize, 0usize);
    for i in 1..n - 1 {
        while before < i && arc[i] - arc[before + 1] >= span {
            before += 1;
        }
        if after < i {
            after = i;
        }
        while after + 1 < n && arc[after] - arc[i] < span {
            after += 1;
        }
        if turning(p[before], p[i], p[after]) > 50.0 && polygon_distance(ring, p[i]) > offset {
            return true;
        }
    }
    false
}

/// The two halves of a closed path simplified with RDP and rejoined into one ring.
fn simplify_closed(a: &[[f32; 2]], b: &[[f32; 2]], start: [f32; 2], eps: f32) -> Vec<[f32; 2]> {
    let mut ring = rdp(&[a, b.get(..1).unwrap_or(&[])].concat(), eps);
    let mut back = rdp(&[b, &[start]].concat(), eps);
    // The halves share the far point and the start.
    ring.pop();
    back.pop();
    ring.extend(back);
    ring
}

/// Whether the closed stroke goes once around its bounds' inscribed ellipse: the signed angular
/// progress between successive samples adds up to one full turn in either direction (small pen
/// reversals cancel). Angular progress rather than sample occupancy accepts a complete ellipse
/// with uneven sampling and rejects an arc that is retraced back to where it started.
fn perimeter_traversal(p: &[[f32; 2]], x0: f32, y0: f32, w: f32, h: f32) -> bool {
    let (rx, ry) = (w / 2.0, h / 2.0);
    if rx <= 0.0 || ry <= 0.0 || p.len() < 2 {
        return false;
    }
    let (cx, cy) = (x0 + rx, y0 + ry);
    let angle = |q: &[f32; 2]| ((q[1] - cy) / ry).atan2((q[0] - cx) / rx);
    let mut previous = angle(&p[0]);
    let (mut position, mut max_position, mut min_position) = (0.0f32, 0.0f32, 0.0f32);
    let (mut max_backward, mut max_forward) = (0.0f32, 0.0f32);
    for q in &p[1..] {
        let next = angle(q);
        let mut delta = next - previous;
        if delta > std::f32::consts::PI {
            delta -= std::f32::consts::TAU;
        } else if delta < -std::f32::consts::PI {
            delta += std::f32::consts::TAU;
        }
        position += delta;
        max_position = max_position.max(position);
        min_position = min_position.min(position);
        max_backward = max_backward.max(max_position - position);
        max_forward = max_forward.max(position - min_position);
        previous = next;
    }
    // One direction must make the lap; the other must stay within small pen reversals, so a full
    // lap followed by a large retraced arc is rejected even though its net turn is a full lap.
    // Measure the largest angular drawdown rather than summing every tiny correction, and cap
    // progress at one lap plus a small overlap at closure.
    let progress = position;
    let lap = 0.95 * std::f32::consts::TAU;
    let wobble = 0.1 * std::f32::consts::TAU;
    let max_lap = std::f32::consts::TAU + 0.1 * std::f32::consts::TAU;
    (progress >= lap && progress <= max_lap && max_backward <= wobble) || (-progress >= lap && -progress <= max_lap && max_forward <= wobble)
}

/// How far the path turns at `b` coming from `a` and going on to `c`, degrees (0 = straight on).
fn turning(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
    let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
    if lu <= 0.0 || lv <= 0.0 {
        return 0.0;
    }
    ((u[0] * v[0] + u[1] * v[1]) / (lu * lv)).clamp(-1.0, 1.0).acos().to_degrees()
}

/// Ramer–Douglas–Peucker simplification of an open path (iterative: no deep recursion on long
/// strokes); keeps both ends.
fn rdp(p: &[[f32; 2]], eps: f32) -> Vec<[f32; 2]> {
    let n = p.len();
    if n < 3 {
        return p.to_vec();
    }
    let mut keep = vec![false; n];
    if let Some(f) = keep.first_mut() {
        *f = true;
    }
    if let Some(l) = keep.last_mut() {
        *l = true;
    }
    let mut stack = vec![(0usize, n - 1)];
    let mut budget: usize = 200000;
    while let Some((a, b)) = stack.pop() {
        if budget == 0 {
            break;
        }
        let (Some(&pa), Some(&pb)) = (p.get(a), p.get(b)) else { continue };
        let mut evals = 0usize;
        let far = (a + 1..b)
            .filter_map(|i| {
                evals += 1;
                Some((i, seg_distance(pa, pb, *p.get(i)?)))
            })
            .fold((a, 0.0), |m, x| if x.1 > m.1 { x } else { m });
        budget = budget.saturating_sub(evals);
        if far.1 > eps
            && let Some(k) = keep.get_mut(far.0)
        {
            *k = true;
            stack.push((a, far.0));
            stack.push((far.0, b));
        }
    }
    p.iter().zip(keep).filter(|(_, k)| *k).map(|(q, _)| *q).collect()
}

/// The bounds of a stroke that goes around its axis-aligned box, when one side is so short that
/// the RDP tolerance would drop its corners. Every point must stay near the box's outline, and
/// the stroke must visit all four corners in the order the sides run: a stroke down one long side
/// and back hugs the outline but never reaches the other short side.
fn thin_rectangle(p: &[[f32; 2]], [x0, y0, w, h]: [f32; 4]) -> Option<(f32, f32, f32, f32)> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    // Hand wobble is a fraction of the short side, with a point's floor: a 4-point side drawn by
    // hand strays about as far as a longer one.
    let tol = (0.25 * w.min(h)).max(1.5);
    let ring = [[x0, y0], [x0 + w, y0], [x0 + w, y0 + h], [x0, y0 + h]];
    if !p.iter().all(|q| polygon_distance(&ring, *q) <= tol) {
        return None;
    }
    // Every connecting segment must stay near the outline too: two samples on the corners can
    // still be joined by a diagonal that cuts across the box.
    if !p.windows(2).all(|pair| segment_within_box(pair[0], pair[1], [x0, y0, w, h], tol)) {
        return None;
    }
    let mut visits = [0usize; 4];
    for (corner, visit) in ring.iter().zip(&mut visits) {
        let nearest = p.iter().enumerate().map(|(i, q)| (i, dist(*corner, *q))).fold((0, f32::INFINITY), |m, x| if x.1 < m.1 { x } else { m });
        if nearest.1 > tol {
            return None;
        }
        *visit = nearest.0;
    }
    // The four corners must be four distinct samples: one sample standing in for two corners is
    // a retrace, not a rectangle.
    if (0..4).any(|i| (i + 1..4).any(|j| visits[i] == visits[j])) {
        return None;
    }
    // One descent is the wrap between the last side and the first: the stroke starts mid-side.
    // A forward traversal has at most one; a reversed one has at least three. Either direction
    // around the box is a rectangle.
    let descents = (0..4).filter(|&i| visits[i] > visits[(i + 1) % 4]).count();
    ((descents <= 1 || descents >= 3) && perimeter_covered(p, &ring, tol)).then_some((x0, y0, w, h))
}

/// Whether the straight segment from `q0` to `q1` stays within `tol` of the outline of the box.
///
/// The endpoints are checked against the outline separately, so only the part of the segment
/// inside the box needs measuring. There the distance to the outline is the minimum of the four
/// distances to the sides; that concave piecewise-linear function reaches its maximum at an end
/// of the inside interval or where two side distances are equal.
fn segment_within_box(q0: [f32; 2], q1: [f32; 2], [x0, y0, w, h]: [f32; 4], tol: f32) -> bool {
    let (x1, y1) = (x0 + w, y0 + h);
    let (dx, dy) = (q1[0] - q0[0], q1[1] - q0[1]);
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for (origin, delta, min, max) in [(q0[0], dx, x0, x1), (q0[1], dy, y0, y1)] {
        if delta == 0.0 {
            if origin < min || origin > max {
                return true;
            }
        } else {
            let (a, b) = ((min - origin) / delta, (max - origin) / delta);
            lo = lo.max(a.min(b));
            hi = hi.min(a.max(b));
        }
    }
    if lo > hi {
        // The whole segment is outside the box, where distance to the outline equals distance to
        // the filled box; that is convex along the segment, so its maximum is at an endpoint.
        return true;
    }
    let sides = [(dx, q0[0] - x0), (-dx, x1 - q0[0]), (dy, q0[1] - y0), (-dy, y1 - q0[1])];
    let clearance = |t: f32| sides.iter().map(|(a, b)| a * t + b).fold(f32::INFINITY, f32::min);
    if clearance(lo).max(clearance(hi)) > tol {
        return false;
    }
    for i in 0..4 {
        for j in i + 1..4 {
            let ((ai, bi), (aj, bj)) = (sides[i], sides[j]);
            if ai != aj {
                let t = (bj - bi) / (ai - aj);
                if t > lo && t < hi && clearance(t) > tol {
                    return false;
                }
            }
        }
    }
    true
}

/// A sample's distance along the perimeter of `ring` from `ring[0]`, and its distance from the
/// ring. Measured in f64: a short side beside a very long one is below an f32 ulp.
fn perimeter_position(q: [f32; 2], ring: &[[f32; 2]]) -> (f64, f64) {
    let n = ring.len();
    let (qx, qy) = (f64::from(q[0]), f64::from(q[1]));
    let mut base = 0.0f64;
    let mut best = (0.0, f64::INFINITY);
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let (ax, ay) = (f64::from(a[0]), f64::from(a[1]));
        let (dx, dy) = (f64::from(b[0]) - ax, f64::from(b[1]) - ay);
        let len = dx.hypot(dy);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 { (((qx - ax) * dx + (qy - ay) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let d = (ax + t * dx - qx).hypot(ay + t * dy - qy);
        // On a dead tie the later side wins: a sample sitting on a corner then counts as the end
        // of the side it arrived on, which is what makes a closing lap land on the perimeter
        // instead of wrapping back to the first corner.
        if d <= best.1 {
            best = (base + t * len, d);
        }
        base += len;
    }
    best
}

/// Whether the closed stroke makes one consistent lap around `ring` in either direction: walking
/// the samples in stroke order must advance along the perimeter by a whole lap, allowing small
/// pen reversals and corner rounding. A stroke that visits every side but retraces them in a
/// scattered order makes no net progress.
fn perimeter_covered(p: &[[f32; 2]], ring: &[[f32; 2]], tol: f32) -> bool {
    let n = ring.len();
    let sides: Vec<f64> = (0..n)
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            (f64::from(b[0]) - f64::from(a[0])).hypot(f64::from(b[1]) - f64::from(a[1]))
        })
        .collect();
    let perimeter: f64 = sides.iter().sum();
    let min_side = sides.iter().copied().fold(f64::INFINITY, f64::min);
    if n < 3 || perimeter <= 0.0 || p.len() < 2 {
        return false;
    }
    let tol = f64::from(tol);
    let mut previous = perimeter_position(p[0], ring).0;
    let (mut position, mut max_position, mut min_position) = (0.0f64, 0.0f64, 0.0f64);
    let (mut max_backward, mut max_forward) = (0.0f64, 0.0f64);
    for q in &p[1..] {
        let s = perimeter_position(*q, ring).0;
        let mut delta = s - previous;
        if delta > 0.5 * perimeter {
            delta -= perimeter;
        } else if delta < -0.5 * perimeter {
            delta += perimeter;
        }
        position += delta;
        max_position = max_position.max(position);
        min_position = min_position.min(position);
        max_backward = max_backward.max(max_position - position);
        max_forward = max_forward.max(position - min_position);
        previous = s;
    }
    // One direction must make a lap; the other must stay within small pen reversals. A large
    // retrace that later completes the lap still draws down far from the furthest progress, while
    // dense pen wobble only backs up by a fraction of a point at a time. More than one lap is
    // rejected, with a small overlap allowed where the stroke closes.
    let gap_allow = tol.min(0.25 * min_side);
    let reversal_allow = (0.05 * perimeter).max(4.0 * tol).min(0.15 * perimeter);
    let max_lap = perimeter + 0.1 * perimeter;
    let net = position;
    (net >= perimeter - gap_allow && net <= max_lap && max_backward <= reversal_allow)
        || (-net >= perimeter - gap_allow && -net <= max_lap && max_forward <= reversal_allow)
}

/// A quadrilateral whose sides run (nearly) across and down the page, alternately.
fn upright(c: &[[f32; 2]]) -> bool {
    let n = c.len();
    let dirs: Vec<Option<bool>> = (0..n)
        .map(|i| {
            let (a, b) = (c.get(i)?, c.get((i + 1) % n)?);
            let deg = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees().rem_euclid(180.0);
            // true: across, false: down; None when it's slanted.
            if deg <= 15.0 || deg >= 165.0 {
                Some(true)
            } else if (75.0..=105.0).contains(&deg) {
                Some(false)
            } else {
                None
            }
        })
        .collect();
    dirs.iter().all(Option::is_some) && (0..n).all(|i| dirs.get(i) != dirs.get((i + 1) % n))
}

/// Whether the four corners are close to right angles: a rectangle at any orientation, as opposed
/// to a parallelogram, rhombus or general quadrilateral.
fn rectangular(c: &[[f32; 2]]) -> bool {
    c.len() == 4
        && (0..4).all(|i| {
            let (Some(a), Some(b), Some(d)) = (c.get((i + 3) % 4), c.get(i), c.get((i + 1) % 4)) else { return false };
            (turning(*a, *b, *d) - 90.0).abs() <= 15.0
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Points along a closed polygon, `per` to a side, with a little deterministic hand wobble.
    fn around(corners: &[[f32; 2]], per: usize) -> Vec<[f32; 2]> {
        let mut out = Vec::new();
        for (i, a) in corners.iter().enumerate() {
            let b = corners[(i + 1) % corners.len()];
            for k in 0..per {
                let t = k as f32 / per as f32;
                let wob = (out.len() as f32 * 1.7).sin() * 0.6;
                out.push([a[0] + (b[0] - a[0]) * t + wob, a[1] + (b[1] - a[1]) * t - wob]);
            }
        }
        out.push(corners[0]);
        out
    }

    #[test]
    fn rectangles_ellipses_lines_and_triangles_are_recognised() {
        // A rectangle, started mid-side as people often do.
        let rect = around(&[[50.0, 10.0], [110.0, 10.0], [110.0, 70.0 + 0.0], [10.0, 70.0], [10.0, 10.0]], 12);
        let Some(InkShape::Rectangle { x, y, w, h }) = recognise(&rect) else { panic!("{:?}", recognise(&rect)) };
        assert!((x - 10.0).abs() < 2.0 && (y - 10.0).abs() < 2.0 && (w - 100.0).abs() < 3.0 && (h - 60.0).abs() < 3.0, "{x} {y} {w} {h}");
        // Nearly square: a square.
        assert_eq!(recognise(&around(&[[0.0, 0.0], [60.0, 0.0], [60.0, 57.0], [0.0, 57.0]], 10)).map(|s| s.name()), Some("square"));
        // An ellipse and a circle.
        let ring = |rx: f32, ry: f32| {
            (0..=64).map(|i| (i as f32 / 64.0) * std::f32::consts::TAU).map(|a| [100.0 + rx * a.cos(), 80.0 + ry * a.sin()]).collect::<Vec<_>>()
        };
        let Some(InkShape::Ellipse { x, w, h, .. }) = recognise(&ring(40.0, 25.0)) else { panic!() };
        assert!((x - 60.0).abs() < 0.5 && (w - 80.0).abs() < 0.5 && (h - 50.0).abs() < 0.5);
        assert_eq!(recognise(&ring(30.0, 29.0)).map(|s| s.name()), Some("circle"));
        // A slightly shaky line keeps its ends.
        let line: Vec<[f32; 2]> = (0..=40).map(|i| i as f32).map(|t| [10.0 + t * 3.0, 20.0 + t + (t * 2.1).sin() * 0.8]).collect();
        assert_eq!(recognise(&line), Some(InkShape::Line { a: line[0], b: line[40] }));
        // A triangle and a pentagon.
        let tri = around(&[[0.0, 80.0], [45.0, 0.0], [90.0, 80.0]], 15);
        let Some(InkShape::Polygon(c)) = recognise(&tri) else { panic!("{:?}", recognise(&tri)) };
        assert_eq!(c.len(), 3);
        let penta: Vec<[f32; 2]> = (0..5)
            .map(|i| (i as f32 / 5.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2)
            .map(|a| [60.0 + 50.0 * a.cos(), 60.0 + 50.0 * a.sin()])
            .collect();
        assert_eq!(recognise(&around(&penta, 12)).map(|s| s.name()), Some("polygon"));
    }

    #[test]
    fn scribbles_ticks_and_hostile_points_stay_ink() {
        // An open zigzag, a hook, a tap and a tiny tick.
        let zigzag: Vec<[f32; 2]> = (0..20).map(|i| [i as f32 * 8.0, if i % 2 == 0 { 0.0 } else { 30.0 }]).collect();
        assert_eq!(recognise(&zigzag), None);
        assert_eq!(recognise(&[[0.0, 0.0], [50.0, 0.0], [50.0, 50.0]]), None);
        assert_eq!(recognise(&[[5.0, 5.0]]), None);
        assert_eq!(recognise(&[[0.0, 0.0], [2.0, 3.0]]), None);
        // A closed scribble with many spikes: not a polygon of eight or fewer corners, not round.
        let star: Vec<[f32; 2]> = (0..=24)
            .map(|i| {
                let a = i as f32 / 24.0 * std::f32::consts::TAU;
                let r = if i % 2 == 0 { 60.0 } else { 20.0 };
                [80.0 + r * a.cos(), 80.0 + r * a.sin()]
            })
            .collect();
        assert_eq!(recognise(&star), None);
        // NaN, infinities and a flood of points never panic.
        let mut junk = vec![[f32::NAN, 1.0], [f32::INFINITY, 2.0], [3.0, f32::NEG_INFINITY]];
        junk.extend(std::iter::repeat_n([1.0, 1.0], MAX_POINTS * 3));
        assert_eq!(recognise(&junk), None);
        assert_eq!(recognise(&[]), None);
        // A finite point outside the range is refused, not dropped: dropping it would turn this
        // bent stroke into the straight line its remaining points describe.
        assert_eq!(recognise(&[[0.0, 0.0], [1e6, 1e6], [100.0, 0.0]]), None);
        assert_eq!(recognise(&[[0.0, 0.0], [-1e7, 0.0], [100.0, 0.0]]), None);
        assert!(recognise(&[[0.0, 0.0], [999_999.0, 0.0], [999_999.0, 10.0]]).is_some(), "just inside the range still works");
    }

    #[test]
    fn a_sparse_straight_sided_ring_is_a_polygon_not_an_ellipse() {
        // The diamond's vertices lie on the inscribed ellipse, but its sides do not: sampling the
        // segment interiors must keep it a polygon.
        let diamond = [[0.0, 50.0], [50.0, 0.0], [100.0, 50.0], [50.0, 100.0], [0.0, 50.0]];
        assert!(matches!(recognise(&diamond), Some(InkShape::Polygon(_))), "{:?}", recognise(&diamond));
    }

    #[test]
    fn a_short_arrow_keeps_its_first_barb() {
        // The first barb drops the distance from the tail by less than a pixel, which the tip
        // search must not treat as a return along the shaft.
        let small = [[0.0, 0.0], [20.0, 0.0], [19.4, -2.0], [20.0, 0.0], [19.4, 2.0]];
        assert!(matches!(recognise(&small), Some(InkShape::Arrow { .. })), "{:?}", recognise(&small));
    }

    #[test]
    fn a_collinear_shaft_jitter_does_not_end_the_tip_search() {
        // A half-point reversal along the shaft before the real tip: the search must recover.
        let jitter = [[0.0, 0.0], [18.0, 0.0], [17.5, 0.0], [20.0, 0.0], [16.0, -4.0], [20.0, 0.0], [16.0, 4.0]];
        let Some(InkShape::Arrow { b, .. }) = recognise(&jitter) else { panic!("{:?}", recognise(&jitter)) };
        assert_eq!(b, [20.0, 0.0]);
    }

    #[test]
    fn an_equal_reach_return_keeps_the_first_tip() {
        // A shaft reversal and the first barb both dip under 0.4 points of reach, so all peaks
        // group together; the equal-reach return must not replace the true tip.
        let arrow = [[0.0, 0.0], [18.0, 0.0], [17.9, 0.0], [20.0, 0.0], [19.7, -1.0], [20.0, 0.0], [19.7, 1.0]];
        let Some(InkShape::Arrow { b, .. }) = recognise(&arrow) else { panic!("{:?}", recognise(&arrow)) };
        assert_eq!(b, [20.0, 0.0]);
        // A 0.1-point return overshoot must not hide the plain tip when shaft jitter begins the
        // group: the tip [20,0] is the second-farthest peak and still qualifies.
        let overshoot = [[0.0, 0.0], [18.0, 0.0], [17.9, 0.0], [20.0, 0.0], [19.7, -1.0], [20.1, 0.0], [19.7, 1.0]];
        let Some(InkShape::Arrow { b, .. }) = recognise(&overshoot) else { panic!("{:?}", recognise(&overshoot)) };
        assert_eq!(b, [20.0, 0.0]);
        // A jittered return with two farther peaks still keeps the shaft-to-barb transition peak.
        let jittered = [[0.0, 0.0], [18.0, 0.0], [17.9, 0.0], [20.0, 0.0], [19.7, -1.0], [20.1, 0.0], [20.05, 0.0], [20.2, 0.0], [19.7, 1.0]];
        let Some(InkShape::Arrow { b, .. }) = recognise(&jittered) else { panic!("{:?}", recognise(&jittered)) };
        assert_eq!(b, [20.0, 0.0]);
        // An off-shaft shaft-jitter point must not reserve an earlier peak ahead of the real tip.
        let early_peak = [[0.0, 0.0], [90.0, 0.0], [89.0, 3.0], [100.0, 0.0], [65.0, -35.0], [100.0, 0.0], [65.0, 35.0]];
        let Some(InkShape::Arrow { b, .. }) = recognise(&early_peak) else { panic!("{:?}", recognise(&early_peak)) };
        assert_eq!(b, [100.0, 0.0]);
        // A shaft-jitter transition may take one reserved slot without excluding the real tip.
        let off_axis = [[0.0, 0.0], [18.0, 0.0], [17.9, 0.6], [20.0, 0.0], [19.7, -1.0], [20.1, 0.0], [20.05, 0.0], [20.2, 0.0], [19.7, 1.0]];
        let Some(InkShape::Arrow { b, .. }) = recognise(&off_axis) else { panic!("{:?}", recognise(&off_axis)) };
        assert_eq!(b, [20.0, 0.0]);
        // Eight shaft-jitter transitions fill the old reservation queue; the farthest transitions
        // keep the real tip eligible whether all eight or only seven jitter pairs are present.
        for start in [10..=17, 11..=17] {
            let mut arrow = vec![[0.0, 0.0]];
            for k in start {
                arrow.extend([[k as f32, 0.0], [k as f32 - 0.1, 0.6]]);
            }
            arrow.extend([[20.0, 0.0], [19.7, -1.0], [20.1, 0.0], [20.05, 0.0], [20.2, 0.0], [19.7, 1.0]]);
            let Some(InkShape::Arrow { b, .. }) = recognise(&arrow) else { panic!("{:?}", recognise(&arrow)) };
            assert_eq!(b, [20.0, 0.0]);
        }
        // Repeated return jitter just past the tip shares its reservation instead of crowding it out.
        let mut repeated = vec![[0.0, 0.0], [18.0, 0.0], [17.9, 0.0], [20.0, 0.0], [19.7, -1.0]];
        for _ in 0..9 {
            repeated.extend([[20.2, 0.0], [19.793, 0.15]]);
        }
        repeated.extend([[20.4, 0.0], [19.7, 1.0]]);
        let Some(InkShape::Arrow { b, .. }) = recognise(&repeated) else { panic!("{:?}", recognise(&repeated)) };
        assert_eq!(b, [20.0, 0.0]);
        // Off-axis return jitter deeper than the shaft-jitter threshold still belongs to the
        // barb excursion that opened it, so nine repeats cannot displace the true tip.
        let mut off_axis_return = vec![[0.0, 0.0], [18.0, 0.0], [17.9, 0.0], [20.0, 0.0], [17.4, -9.6]];
        for _ in 0..9 {
            off_axis_return.extend([[20.2, 0.0], [19.793, 0.7]]);
        }
        off_axis_return.extend([[20.4, 0.0], [17.4, 9.6]]);
        let Some(InkShape::Arrow { b, .. }) = recognise(&off_axis_return) else { panic!("{:?}", recognise(&off_axis_return)) };
        assert_eq!(b, [20.0, 0.0]);
        // A shaft-jitter transition close in reach to the actual tip stays a separate reservation.
        let nearby = [[0.0, 0.0], [19.8, 0.0], [19.7, 0.7], [20.0, 0.0], [19.7, -1.0], [20.1, 0.0], [20.05, 0.0], [20.2, 0.0], [19.7, 1.0]];
        let Some(InkShape::Arrow { b, .. }) = recognise(&nearby) else { panic!("{:?}", recognise(&nearby)) };
        assert_eq!(b, [20.0, 0.0]);
    }

    #[test]
    fn a_short_wide_angle_barb_keeps_the_tip_in_the_search() {
        // Barbs at 5.2 % of a 20 pt shaft and 73 degrees: they leave the shaft by about a point
        // while barely coming back toward the tail.
        let wide = [[0.0, 0.0], [20.0, 0.0], [19.7, -1.0], [20.0, 0.0], [19.7, 1.0]];
        assert!(matches!(recognise(&wide), Some(InkShape::Arrow { .. })), "{:?}", recognise(&wide));
    }

    #[test]
    fn a_small_off_shaft_jitter_does_not_end_the_tip_search() {
        let jitter = [[0.0, 0.0], [18.0, 0.0], [17.9, 0.3], [20.0, 0.0], [16.0, -4.0], [20.0, 0.0], [16.0, 4.0]];
        let Some(InkShape::Arrow { b, .. }) = recognise(&jitter) else { panic!("{:?}", recognise(&jitter)) };
        assert_eq!(b, [20.0, 0.0]);
    }

    #[test]
    fn a_ten_point_arrow_is_an_arrow_not_a_line() {
        // The barbs sit within the line's chord allowance, so the arrow test has to run first.
        let short = [[0.0, 0.0], [10.0, 0.0], [9.85, -0.5], [10.0, 0.0], [9.85, 0.5]];
        assert!(matches!(recognise(&short), Some(InkShape::Arrow { .. })), "{:?}", recognise(&short));
    }

    #[test]
    fn a_short_arrow_recovers_from_shaft_jitter() {
        // The jitter sits 3.7 % of the reach off the shaft but returns to a farther point, so it
        // is not the head; the barbs are 45 degrees on a 6 pt shaft.
        let jitter = [[0.0, 0.0], [5.4, 0.0], [5.3, 0.2], [6.0, 0.0], [4.8, -1.2], [6.0, 0.0], [4.8, 1.2]];
        let Some(InkShape::Arrow { b, .. }) = recognise(&jitter) else { panic!("{:?}", recognise(&jitter)) };
        assert_eq!(b, [6.0, 0.0]);
    }

    #[test]
    fn a_minimum_size_arrow_keeps_its_barbs() {
        // A 6 pt shaft (the minimum) with 5.3 % barbs at 71 degrees: both search bounds must scale.
        let tiny = [[0.0, 0.0], [6.0, 0.0], [5.9, -0.3], [6.0, 0.0], [5.9, 0.3]];
        assert!(matches!(recognise(&tiny), Some(InkShape::Arrow { .. })), "{:?}", recognise(&tiny));
    }

    #[test]
    fn a_small_square_far_from_the_origin_keeps_its_area() {
        // f32 cross products of these coordinates cancel; the shoelace runs on translated f64s.
        let square = [[524_288.0, 524_288.0], [524_296.0, 524_288.0], [524_296.0, 524_296.0], [524_288.0, 524_296.0], [524_288.0, 524_288.0]];
        let Some(InkShape::Rectangle { w, h, .. }) = recognise(&square) else { panic!("{:?}", recognise(&square)) };
        assert!((w - 8.0).abs() < 1e-3 && (h - 8.0).abs() < 1e-3, "{w} {h}");
    }

    #[test]
    fn a_tiny_triangle_far_from_the_origin_keeps_its_area() {
        // Subtracting in f32 rounds both translated vertices together; widening first keeps the
        // 0.0625-point height and the enclosed area positive.
        let tiny = [[-900_000.0, -900_000.0], [900_000.0, 900_000.0], [900_000.0, 900_000.0 + 0.0625], [-900_000.0, -900_000.0]];
        let area = polygon_area(&tiny);
        assert!((area - 56_250.0).abs() < 1e-3, "{area}");
        assert!(matches!(recognise(&tiny), Some(InkShape::Polygon(c)) if c.len() == 3), "{:?}", recognise(&tiny));
        // A quarter-point short side is swallowed by f32 at the 2.5e6-point perimeter's magnitude,
        // so the lap walk must not measure the perimeter in f32.
        let quarter = [[-900_000.0, -900_000.0], [900_000.0, 900_000.0], [900_000.0, 900_000.0 + 0.25], [-900_000.0, -900_000.0]];
        assert!(matches!(recognise(&quarter), Some(InkShape::Polygon(c)) if c.len() == 3), "{:?}", recognise(&quarter));
        assert_eq!(polygon_area(&[[0.0, 0.0], [1.0, 1.0], [2.0, 2.0]]), 0.0);
    }

    #[test]
    fn a_narrow_rectangle_keeps_its_four_corners() {
        // A side shorter than a tenth of the diagonal is not a crowded corner when all four
        // corners turn at a right angle: the 8-point side of a 100 x 8 rectangle must keep both
        // of its ends, or the rectangle is reported as the triangle that is left.
        let thin = [[0.0, 0.0], [100.0, 0.0], [100.0, 8.0], [0.0, 8.0], [0.0, 0.0]];
        let Some(InkShape::Rectangle { w, h, .. }) = recognise(&thin) else { panic!("{:?}", recognise(&thin)) };
        assert!((w - 100.0).abs() < 1e-3 && (h - 8.0).abs() < 1e-3, "{w} {h}");
        // The same shape drawn by hand, 15 points deep on a 200-point diagonal.
        let long = around(&[[0.0, 0.0], [200.0, 0.0], [200.0, 15.0], [0.0, 15.0]], 12);
        assert_eq!(recognise(&long).map(|s| s.name()), Some("rectangle"), "{:?}", recognise(&long));
    }

    #[test]
    fn a_narrow_rotated_rectangle_keeps_its_four_corners() {
        // A 100 x 5.66 rectangle turned 45 degrees: the short-side corners sit 5.65 points from
        // their RDP chords, under the 7.35-point tolerance, and the ring is not upright. Its right
        // angles are the shape, so both must survive simplification and the crowded-corner merge.
        let thin = [[0.0, 0.0], [100.0, 100.0], [96.0, 104.0], [-4.0, 4.0], [0.0, 0.0]];
        let Some(InkShape::Polygon(c)) = recognise(&thin) else { panic!("{:?}", recognise(&thin)) };
        assert_eq!(c.len(), 4, "{c:?}");
        // An 11.31-point short side survives RDP but used to lose one corner in the merge.
        let wider = [[0.0, 0.0], [100.0, 100.0], [92.0, 108.0], [-8.0, 8.0], [0.0, 0.0]];
        let Some(InkShape::Polygon(c)) = recognise(&wider) else { panic!("{:?}", recognise(&wider)) };
        assert_eq!(c.len(), 4, "{c:?}");
        // A 100 x 2.83 rectangle: its short-side corners sit 2.83 from the split chords, under the
        // first finer tolerance, so the tolerance keeps halving until the corners survive.
        let thinner = [[0.0, 0.0], [100.0, 100.0], [98.0, 102.0], [-2.0, 2.0], [0.0, 0.0]];
        let Some(InkShape::Polygon(c)) = recognise(&thinner) else { panic!("{:?}", recognise(&thinner)) };
        assert_eq!(c.len(), 4, "{c:?}");
        // Starting mid-side must not leave a triangle that drops the two long-side corners.
        let mid = [[60.0, 60.0], [100.0, 100.0], [96.0, 104.0], [-4.0, 4.0], [0.0, 0.0], [60.0, 60.0]];
        let Some(InkShape::Polygon(c)) = recognise(&mid) else { panic!("{:?}", recognise(&mid)) };
        assert_eq!(c.len(), 4, "{c:?}");
    }

    #[test]
    fn a_rectangle_thinner_than_the_rdp_tolerance_is_still_a_rectangle() {
        // The short side's corners lie 3.997 from the diagonal while the RDP tolerance is 5.004:
        // both are dropped before the crowded-corner merge runs, so the bounds are the shape.
        let flat = [[0.0, 0.0], [100.0, 0.0], [100.0, 4.0], [0.0, 4.0], [0.0, 0.0]];
        let Some(InkShape::Rectangle { x, y, w, h }) = recognise(&flat) else { panic!("{:?}", recognise(&flat)) };
        assert_eq!((x, y, w, h), (0.0, 0.0, 100.0, 4.0));
        // 10:1 and 15:1 drawn by hand: the short side is below a tenth of the diagonal.
        for (w, h) in [(100.0, 4.0), (100.0, 10.0), (200.0, 15.0)] {
            let hand = around(&[[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]], 12);
            assert_eq!(recognise(&hand).map(|s| s.name()), Some("rectangle"), "{w}x{h}: {:?}", recognise(&hand));
        }
    }

    #[test]
    fn a_sparse_ellipse_still_fills_the_sectors() {
        // 13 samples at 30 degrees still add up to a full turn: the traversal check follows
        // angular progress rather than requiring a sample in every sector.
        let sparse: Vec<[f32; 2]> = (0..=12).map(|i| i as f32 * 30.0f32.to_radians()).map(|a| [50.0 + 50.0 * a.cos(), 2.0 + 2.0 * a.sin()]).collect();
        assert!(matches!(recognise(&sparse), Some(InkShape::Ellipse { .. })), "{:?}", recognise(&sparse));
    }

    #[test]
    fn ellipse_traversal_follows_angular_progress() {
        let ellipse = |deg: f32| {
            let a = deg.to_radians();
            [50.0 + 50.0 * a.cos(), 2.0 + 2.0 * a.sin()]
        };
        // A complete ellipse with no sample in the 135..180 degree sector: the segment across it
        // still passes through the sector.
        let angles = [0.0, 30.0, 60.0, 90.0, 120.0, 130.0, 180.0, 210.0, 240.0, 270.0, 300.0, 330.0, 360.0];
        let uneven: Vec<[f32; 2]> = angles.into_iter().map(ellipse).collect();
        assert!(matches!(recognise(&uneven), Some(InkShape::Ellipse { .. })), "{:?}", recognise(&uneven));
        // 0..340 and back: every sector has a sample, but the net turn is zero.
        let mut retraced: Vec<[f32; 2]> = (0..=68).map(|i| ellipse(i as f32 * 5.0)).collect();
        retraced.extend(retraced.clone().into_iter().rev());
        assert!(!matches!(recognise(&retraced), Some(InkShape::Ellipse { .. })), "{:?}", recognise(&retraced));
        // Two diameters through the centre: the samples sit on the ellipse and the crossings
        // cancel in the angular sum, but the segment midpoints cross the interior.
        let clean: Vec<[f32; 2]> = (0..2048)
            .map(|i| {
                let a = i as f32 / 2048.0 * std::f32::consts::TAU;
                [50.0 + 50.0 * a.cos(), 2.0 + 2.0 * a.sin()]
            })
            .collect();
        // One full lap, then the first 90 degrees traced again and retraced: the extra arc cancels
        // in net progress, but its reverse travel is large.
        let mut lapped: Vec<[f32; 2]> = (0..=72).map(|i| ellipse(i as f32 * 5.0)).collect();
        lapped.extend((1..=18).map(|i| ellipse(i as f32 * 5.0)));
        lapped.extend((0..18).rev().map(|i| ellipse(i as f32 * 5.0)));
        assert!(!matches!(recognise(&lapped), Some(InkShape::Ellipse { .. })), "{:?}", recognise(&lapped));
        let mut crossed = vec![[100.0, 2.0], [0.0, 2.0], [100.0, 2.0]];
        crossed.extend(clean.clone());
        assert!(!matches!(recognise(&crossed), Some(InkShape::Ellipse { .. })), "{:?}", recognise(&crossed));
        assert!(matches!(recognise(&clean), Some(InkShape::Ellipse { .. })), "{:?}", recognise(&clean));
        // A circle with a half-degree correction after every degree still makes one lap; the
        // tiny reversals must not accumulate past the wobble allowance.
        let circle = |deg: f32| {
            let a = deg.to_radians();
            [50.0 + 50.0 * a.cos(), 50.0 + 50.0 * a.sin()]
        };
        let mut corrected = vec![circle(0.0)];
        for deg in 1..=360 {
            corrected.push(circle(deg as f32));
            if deg < 360 {
                corrected.push(circle(deg as f32 - 0.5));
            }
        }
        assert!(matches!(recognise(&corrected), Some(InkShape::Ellipse { .. })), "{:?}", recognise(&corrected));
    }

    #[test]
    fn a_medium_aspect_ellipse_is_an_ellipse() {
        // 100 x 15 is above the thin branch's 10:1 gate and below the old 0.2*size gate; a good
        // radius fit still makes it an ellipse.
        let ellipse: Vec<[f32; 2]> =
            (0..=64).map(|i| i as f32 / 64.0 * std::f32::consts::TAU).map(|a| [50.0 + 50.0 * a.cos(), 7.5 + 7.5 * a.sin()]).collect();
        assert!(matches!(recognise(&ellipse), Some(InkShape::Ellipse { .. })), "{:?}", recognise(&ellipse));
    }

    #[test]
    fn a_vertex_on_a_nonadjacent_edge_is_not_a_polygon() {
        let touching = [[0.0, 0.0], [0.0, 100.0], [50.0, 0.0], [100.0, 100.0], [100.0, 0.0], [0.0, 0.0]];
        assert!(!matches!(recognise(&touching), Some(InkShape::Polygon(_))), "{:?}", recognise(&touching));
    }

    #[test]
    fn a_looping_barb_is_not_an_arrow() {
        // The first head excursion goes out to 100,-20 and back to 80,0: a triangular loop, not
        // the straight barb of an arrow.
        let looped = [[0.0, 0.0], [100.0, 0.0], [80.0, -20.0], [100.0, -20.0], [80.0, 0.0], [100.0, 0.0], [80.0, 20.0]];
        assert!(!matches!(recognise(&looped), Some(InkShape::Arrow { .. })), "{:?}", recognise(&looped));
    }

    #[test]
    fn a_retraced_arc_is_not_an_ellipse() {
        // 0..270 degrees and back: the radius RMS is as low as a circle's, but the last quadrant
        // is never drawn, so the perimeter traversal check rejects it.
        let mut arc: Vec<[f32; 2]> =
            (0..=54).map(|i| i as f32 * 5.0f32.to_radians()).map(|a| [100.0 + 50.0 * a.cos(), 100.0 + 50.0 * a.sin()]).collect();
        arc.extend(arc.clone().into_iter().rev());
        assert_eq!(recognise(&arc), None, "{:?}", recognise(&arc));
    }

    #[test]
    fn a_sparse_overshoot_with_short_barbs_keeps_the_earlier_tip() {
        // The 102 return overshoots the 100 tip by two points: the farther candidate leaves one
        // barb, so the complete head validation must fall back to the earlier tip.
        let arrow = [[0.0, 0.0], [100.0, 0.0], [95.0, -5.0], [102.0, 0.0], [95.0, 5.0]];
        let Some(InkShape::Arrow { b, .. }) = recognise(&arrow) else { panic!("{:?}", recognise(&arrow)) };
        assert_eq!(b, [100.0, 0.0]);
    }

    #[test]
    fn a_densely_sampled_square_is_still_a_rectangle() {
        // 600 samples a side stays under the 4,000-point limit; the simplifier must still reduce it
        // to its four corners rather than a point-count cutoff skipping polygon fitting.
        let dense = around(&[[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]], 600);
        assert_eq!(dense.len(), 2401);
        assert!(matches!(recognise(&dense), Some(InkShape::Rectangle { .. })), "{:?}", recognise(&dense));
    }

    #[test]
    fn a_sparse_return_that_overshoots_the_tip_keeps_it() {
        // The first barb returns to 102 on a 100-point shaft: the farther sample must not become
        // the tip, or the first barb is swallowed and only one head remains.
        let arrow = [[0.0, 0.0], [100.0, 0.0], [85.0, -15.0], [102.0, 0.0], [85.0, 15.0]];
        let Some(InkShape::Arrow { b, .. }) = recognise(&arrow) else { panic!("{:?}", recognise(&arrow)) };
        assert_eq!(b, [100.0, 0.0]);
    }

    #[test]
    fn a_long_thin_ellipse_is_an_ellipse_not_a_rectangle() {
        // It hugs the same box, but its points sit on the inscribed ellipse: only a stroke that
        // goes around the box's sides is a rectangle.
        let flat: Vec<[f32; 2]> =
            (0..=64).map(|i| i as f32 / 64.0 * std::f32::consts::TAU).map(|a| [50.0 + 50.0 * a.cos(), 2.0 + 2.0 * a.sin()]).collect();
        assert!(matches!(recognise(&flat), Some(InkShape::Ellipse { .. })), "{:?}", recognise(&flat));
    }

    #[test]
    fn a_crowded_corner_is_still_merged() {
        // A short step between two right angles on a longer outline is a crowded corner: one of
        // the pair goes, so the six corners never reach the caller.
        let stepped = around(&[[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [92.0, 60.0], [92.0, 52.0], [0.0, 52.0]], 12);
        let Some(InkShape::Polygon(c)) = recognise(&stepped) else { panic!("{:?}", recognise(&stepped)) };
        assert_eq!(c.len(), 4, "{c:?}");
        // The crowded step merges away, leaving the four outer corners.
        let expected = [[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 52.0]];
        for (got, want) in c.iter().zip(expected) {
            assert!(dist(*got, want) < 1.5, "{got:?} vs {want:?}");
        }
    }

    #[test]
    fn a_retraced_ring_is_not_a_polygon() {
        // It only retraces an L: the reported corners repeat a point and enclose nothing.
        assert_eq!(recognise(&[[0.0, 0.0], [100.0, 0.0], [0.0, 0.0], [0.0, 100.0], [0.0, 0.0]]), None);
    }

    #[test]
    fn a_triangle_that_retraces_a_side_is_not_a_polygon() {
        // Every sample lies on the fitted triangle and every corner is visited, but the first side
        // is drawn, reversed and drawn again: the stroke makes no lap around the ring.
        assert!(!matches!(recognise(&[[0.0, 0.0], [80.0, 0.0], [20.0, 0.0], [100.0, 0.0], [50.0, 100.0], [0.0, 0.0]]), Some(InkShape::Polygon(_))));
        // The same triangle drawn cleanly is still a polygon, and so is a clean pentagon.
        assert!(matches!(recognise(&[[0.0, 0.0], [100.0, 0.0], [50.0, 100.0], [0.0, 0.0]]), Some(InkShape::Polygon(_))));
        let pentagon = [[50.0, 0.0], [100.0, 40.0], [80.0, 100.0], [20.0, 100.0], [0.0, 40.0], [50.0, 0.0]];
        assert!(matches!(recognise(&pentagon), Some(InkShape::Polygon(_))), "{:?}", recognise(&pentagon));
    }

    #[test]
    fn a_near_collinear_vertex_is_not_contact() {
        // At 1e6-point coordinates the two products in the cross product exceed an f32 ulp, so a
        // small non-zero orientation rounds to zero and the contact branch reads the vertex as
        // sitting on the edge. The orientation test must stay in f64.
        let (a, b) = ([0.0, 0.0], [1_000_001.0, 1_000_000.0]);
        let (c, d) = ([500_000.0, 499_999.5], [500_000.0, 499_998.0]);
        assert!(!segments_cross(a, b, c, d), "c is just off the edge, not on it");
    }

    #[test]
    fn a_straight_sided_ring_is_a_polygon_whatever_the_sampling() {
        // A regular octagon's vertices sit on the inscribed circle; its sides do not.
        let octagon: Vec<[f32; 2]> =
            (0..=8).map(|i| i as f32 / 8.0 * std::f32::consts::TAU + 0.3).map(|a| [100.0 + 60.0 * a.cos(), 100.0 + 60.0 * a.sin()]).collect();
        assert!(matches!(recognise(&octagon), Some(InkShape::Polygon(c)) if c.len() == 8), "{:?}", recognise(&octagon));
        // The diamond again, with twenty samples bunched at each corner: same geometry.
        let corners = [[0.0, 50.0], [50.0, 0.0], [100.0, 50.0], [50.0, 100.0], [0.0, 50.0]];
        let mut bunched = Vec::new();
        for pair in corners.windows(2) {
            for k in 0..20 {
                let t = k as f32 / 20.0 * 0.2;
                bunched.push([pair[0][0] + (pair[1][0] - pair[0][0]) * t, pair[0][1] + (pair[1][1] - pair[0][1]) * t]);
            }
        }
        bunched.push(corners[0]);
        assert!(matches!(recognise(&bunched), Some(InkShape::Polygon(_))), "{:?}", recognise(&bunched));
    }

    /// A stroke drawn as a shaft from `tail` to `tip`, then both barbs of a head (back to the
    /// tip between them).
    fn arrow_stroke(tail: [f32; 2], tip: [f32; 2], barb: f32, spread_deg: f32) -> Vec<[f32; 2]> {
        arrow_stroke_n(tail, tip, barb, spread_deg, 24, 5)
    }

    /// Points from `a` towards `b` (not including `b`), `n` of them.
    fn line(a: [f32; 2], b: [f32; 2], n: usize) -> Vec<[f32; 2]> {
        (0..n).map(|k| k as f32 / n as f32).map(|t| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]).collect()
    }

    /// An arrow sampled as a pen samples it: about one point per point of travel.
    fn dense_arrow(tail: [f32; 2], tip: [f32; 2], barb: f32, spread_deg: f32) -> Vec<[f32; 2]> {
        arrow_stroke_n(tail, tip, barb, spread_deg, dist(tail, tip).round() as usize, (barb.round() as usize).max(2))
    }

    /// `arrow_stroke` with `n` shaft points and `m` points per barb pass.
    fn arrow_stroke_n(tail: [f32; 2], tip: [f32; 2], barb: f32, spread_deg: f32, n: usize, m: usize) -> Vec<[f32; 2]> {
        let back = (tail[1] - tip[1]).atan2(tail[0] - tip[0]);
        let barb_end = |sign: f32| {
            let a = back + sign * spread_deg.to_radians();
            [tip[0] + barb * a.cos(), tip[1] + barb * a.sin()]
        };
        let mut pts = line(tail, tip, n);
        pts.extend(line(tip, barb_end(1.0), m));
        pts.extend(line(barb_end(1.0), tip, m));
        pts.extend(line(tip, barb_end(-1.0), m));
        pts.push(barb_end(-1.0));
        pts
    }

    #[test]
    fn arrows_drawn_in_one_stroke_are_recognised_in_any_direction() {
        for (tail, tip) in [
            ([20.0, 100.0], [180.0, 100.0]),
            ([180.0, 100.0], [20.0, 100.0]),
            ([100.0, 20.0], [100.0, 180.0]),
            ([100.0, 180.0], [100.0, 20.0]),
            ([30.0, 30.0], [150.0, 120.0]),
            ([150.0, 120.0], [30.0, 30.0]),
        ] {
            let stroke = arrow_stroke(tail, tip, 25.0, 30.0);
            let Some(InkShape::Arrow { a, b, head_at_end, head_at_start }) = recognise(&stroke) else {
                panic!("{tail:?}->{tip:?}: {:?}", recognise(&stroke))
            };
            assert!(head_at_end && !head_at_start);
            assert!(dist(a, tail) < 3.0 && dist(b, tip) < 3.0, "{a:?} {b:?} for {tail:?} {tip:?}");
            assert_eq!(recognise(&stroke).map(|s| s.name()), Some("arrow"));
        }
        // Head first, then the shaft: the same arrow.
        let mut reversed = arrow_stroke([20.0, 100.0], [180.0, 100.0], 25.0, 30.0);
        reversed.reverse();
        let Some(InkShape::Arrow { a, b, .. }) = recognise(&reversed) else { panic!("{:?}", recognise(&reversed)) };
        assert!(dist(a, [20.0, 100.0]) < 3.0 && dist(b, [180.0, 100.0]) < 3.0, "{a:?} {b:?}");
    }

    #[test]
    fn lines_vs_barbs_hooks_and_scribbles_are_not_arrows() {
        let stroke = arrow_stroke([20.0, 100.0], [180.0, 100.0], 25.0, 30.0);
        // A plain line stays a line.
        let line: Vec<[f32; 2]> = (0..=30).map(|i| [20.0 + i as f32 * 5.0, 100.0]).collect();
        assert_eq!(recognise(&line).map(|s| s.name()), Some("line"));
        // A "V" alone is not an arrow (nor anything).
        let v = [[100.0, 100.0], [75.0, 87.5], [100.0, 100.0], [75.0, 112.5]];
        assert_eq!(recognise(&v), None);
        assert_eq!(recognise(&[[75.0, 87.5], [100.0, 100.0], [75.0, 112.5]]), None);
        // A line with one barb (a hook) is not an arrow.
        let hook = &stroke[..34];
        assert!(!matches!(recognise(hook), Some(InkShape::Arrow { .. })), "{:?}", recognise(hook));
        // Barbs outside 15..75 degrees, or too long or too short, are not heads.
        for (barb, spread) in [(25.0, 5.0), (25.0, 88.0), (100.0, 30.0), (1.0, 30.0)] {
            let s = arrow_stroke([20.0, 100.0], [180.0, 100.0], barb, spread);
            assert!(!matches!(recognise(&s), Some(InkShape::Arrow { .. })), "barb {barb} spread {spread}");
        }
        // Both barbs on the same side are not a head.
        let lopsided = [[20.0, 100.0], [180.0, 100.0], [155.0, 87.0], [180.0, 100.0], [158.0, 80.0]];
        assert!(!matches!(recognise(&lopsided), Some(InkShape::Arrow { .. })));
        // A zigzag scribble stays ink.
        let zig: Vec<[f32; 2]> = (0..9).map(|i| [i as f32 * 20.0, if i % 2 == 0 { 0.0 } else { 40.0 }]).collect();
        assert_eq!(recognise(&zig), None);
    }

    #[test]
    fn hostile_arrow_points_never_panic() {
        let mut junk = arrow_stroke([20.0, 100.0], [180.0, 100.0], 25.0, 30.0);
        junk.insert(3, [f32::NAN, 5.0]);
        junk.push([f32::INFINITY, 1.0]);
        assert!(matches!(recognise(&junk), Some(InkShape::Arrow { .. })));
        let huge: Vec<[f32; 2]> = (0..MAX_POINTS * 2).map(|i| [(i % 977) as f32, ((i * 31) % 541) as f32]).collect();
        let _ = recognise(&huge);
        let _ = recognise(&[[1e5, 1e5], [-1e5, 1e5], [1e5, -1e5], [-1e5, -1e5], [0.0, 0.0]]);
        let _ = recognise(&[[0.0, 0.0]; 7]);
    }

    /// An arrow as a hand draws it: the shaft sags by `bow` and wobbles, the tip may be rounded,
    /// and each barb has its own length and angle (`(length, degrees)`, left then right).
    fn hand_arrow(tail: [f32; 2], tip: [f32; 2], bow: f32, round_tip: bool, barbs: [(f32, f32); 2]) -> Vec<[f32; 2]> {
        hand_arrow_n(tail, tip, bow, round_tip, barbs, 30, 6)
    }

    /// `hand_arrow` with `n` shaft points and `m` points per barb pass.
    fn hand_arrow_n(tail: [f32; 2], tip: [f32; 2], bow: f32, round_tip: bool, barbs: [(f32, f32); 2], n: usize, m: usize) -> Vec<[f32; 2]> {
        let len = dist(tail, tip);
        let dir = [(tip[0] - tail[0]) / len, (tip[1] - tail[1]) / len];
        let normal = [-dir[1], dir[0]];
        let mut pts: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                let t = i as f32 / n as f32;
                let off = bow * 4.0 * t * (1.0 - t) + (i as f32 * 1.7).sin() * 0.6;
                [tail[0] + (tip[0] - tail[0]) * t + normal[0] * off, tail[1] + (tip[1] - tail[1]) * t + normal[1] * off]
            })
            .collect();
        let back = (tail[1] - tip[1]).atan2(tail[0] - tip[0]);
        let end = |(l, deg): (f32, f32), sign: f32| {
            let a = back + sign * deg.to_radians();
            [tip[0] + l * a.cos(), tip[1] + l * a.sin()]
        };
        let seg = |a: [f32; 2], b: [f32; 2], n: usize| -> Vec<[f32; 2]> {
            (0..n).map(|k| k as f32 / n as f32).map(|t| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]).collect()
        };
        let (e1, e2) = (end(barbs[0], 1.0), end(barbs[1], -1.0));
        if round_tip {
            pts.extend([[tip[0] + dir[0] * 1.0 + normal[0] * 1.5, tip[1] + dir[1] * 1.0 + normal[1] * 1.5]]);
        } else {
            pts.push(tip);
        }
        pts.extend(seg(tip, e1, m));
        pts.extend(seg(e1, tip, m));
        if round_tip {
            pts.push([tip[0] + dir[0] * 1.0 - normal[0] * 1.5, tip[1] + dir[1] * 1.0 - normal[1] * 1.5]);
        }
        pts.extend(seg(tip, e2, m));
        pts.push(e2);
        pts
    }

    #[test]
    fn hand_drawn_arrows_with_bowed_wobbly_shafts_rounded_tips_and_uneven_barbs_are_arrows() {
        let (tail, tip) = ([20.0, 100.0], [180.0, 100.0]);
        let sym = [(25.0, 30.0), (25.0, 30.0)];
        let is_arrow = |pts: &[[f32; 2]]| matches!(recognise(pts), Some(InkShape::Arrow { .. }));
        // Wobble alone (about 0.6 pt), a 4 pt sag over 160 pt, and both bowed the other way.
        assert!(is_arrow(&hand_arrow(tail, tip, 0.0, false, sym)), "wobble");
        assert!(is_arrow(&hand_arrow(tail, tip, 4.0, false, sym)), "bowed");
        assert!(is_arrow(&hand_arrow(tail, tip, -4.0, false, sym)), "bowed the other way");
        // A rounded tip, and slightly asymmetric barbs (20 at 25 degrees, 30 at 40).
        assert!(is_arrow(&hand_arrow(tail, tip, 0.0, true, sym)), "rounded tip");
        assert!(is_arrow(&hand_arrow(tail, tip, 2.0, false, [(20.0, 25.0), (30.0, 40.0)])), "asymmetric");
        // All at once, going up and to the left, and head first.
        let all = hand_arrow([180.0, 160.0], [40.0, 30.0], 4.0, true, [(20.0, 25.0), (30.0, 40.0)]);
        let Some(InkShape::Arrow { a, b, .. }) = recognise(&all) else { panic!("{:?}", recognise(&all)) };
        assert!(dist(a, [180.0, 160.0]) < 3.0 && dist(b, [40.0, 30.0]) < 3.0, "{a:?} {b:?}");
        let mut rev = all;
        rev.reverse();
        assert!(is_arrow(&rev), "head first");
    }

    #[test]
    fn the_barb_limits_are_the_ones_that_are_detected() {
        let (tail, tip) = ([20.0, 100.0], [180.0, 100.0]); // a 160 pt shaft
        let is_arrow = |l: f32, deg: f32| matches!(recognise(&arrow_stroke(tail, tip, l, deg)), Some(InkShape::Arrow { .. }));
        // Length 5 to 50 % of the shaft (8 to 80 pt), angle 15 to 75 degrees.
        assert!(is_arrow(8.5, 30.0) && is_arrow(79.0, 30.0));
        assert!(!is_arrow(6.0, 30.0) && !is_arrow(88.0, 30.0));
        assert!(is_arrow(25.0, 17.0) && is_arrow(25.0, 73.0));
        assert!(!is_arrow(25.0, 11.0) && !is_arrow(25.0, 80.0));
    }

    #[test]
    fn letters_and_hooks_are_not_arrows() {
        // A "Y" in both orders: arm to the fork, down the stem; stem up, then the other arm.
        let y_down = [[40.0, 0.0], [60.0, 30.0], [80.0, 0.0], [60.0, 30.0], [60.0, 90.0]];
        assert_eq!(recognise(&y_down), None);
        let y_up = [[60.0, 90.0], [60.0, 30.0], [40.0, 0.0], [60.0, 30.0], [80.0, 0.0]];
        assert_eq!(recognise(&y_up), None);
        // A print "k": stem down, up to the middle, out to the upper right, back, out to the lower right.
        let k = [[0.0, 0.0], [0.0, 100.0], [0.0, 60.0], [40.0, 30.0], [0.0, 60.0], [40.0, 100.0]];
        assert_eq!(recognise(&k), None);
        // A "k" drawn top, middle, upper right, middle, lower right.
        let k2 = [[0.0, 0.0], [0.0, 60.0], [40.0, 30.0], [0.0, 60.0], [40.0, 100.0]];
        assert_eq!(recognise(&k2), None);
        // A checkmark, an "L", a "V" and a line with one barb.
        assert_eq!(recognise(&[[0.0, 40.0], [20.0, 70.0], [90.0, 0.0]]), None);
        assert_eq!(recognise(&[[0.0, 0.0], [0.0, 80.0], [50.0, 80.0]]), None);
        let hook = &arrow_stroke([20.0, 100.0], [180.0, 100.0], 25.0, 30.0)[..34];
        assert_eq!(recognise(hook), None);
        let zig: Vec<[f32; 2]> = (0..9).map(|i| [i as f32 * 20.0, if i % 2 == 0 { 0.0 } else { 40.0 }]).collect();
        assert_eq!(recognise(&zig), None);
    }

    #[test]
    fn a_return_that_overshoots_the_tip_still_makes_an_arrow() {
        let (tail, tip) = ([20.0, 100.0], [180.0, 100.0]);
        // Shaft to the tip, first barb, back past the tip by 2 pt, then the second barb.
        let barb = |sign: f32| {
            let a = std::f32::consts::PI + sign * 30.0f32.to_radians();
            [tip[0] + 25.0 * a.cos(), tip[1] + 25.0 * a.sin()]
        };
        let over = [tip[0] + 2.0, tip[1]];
        let line = |a: [f32; 2], b: [f32; 2], n: usize| -> Vec<[f32; 2]> {
            (0..n).map(|k| k as f32 / n as f32).map(|t| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]).collect()
        };
        let mut stroke = line(tail, tip, 24);
        stroke.extend(line(tip, barb(1.0), 5));
        stroke.extend(line(barb(1.0), over, 5));
        stroke.extend(line(over, barb(-1.0), 5));
        stroke.push(barb(-1.0));
        let Some(InkShape::Arrow { a, b, .. }) = recognise(&stroke) else { panic!("{:?}", recognise(&stroke)) };
        assert!(dist(a, tail) < 3.0 && dist(b, tip) < 3.0, "{a:?} {b:?}");
        // Head first: the same stroke backwards.
        stroke.reverse();
        let Some(InkShape::Arrow { a, b, .. }) = recognise(&stroke) else { panic!("{:?}", recognise(&stroke)) };
        assert!(dist(a, tail) < 3.0 && dist(b, tip) < 3.0, "{a:?} {b:?}");
    }

    #[test]
    fn densely_sampled_arrows_keep_their_tip_and_barb_limits() {
        // A pen samples about every point; the tip must still be where the head was drawn.
        for (tail, tip) in [([20.0, 100.0], [180.0, 100.0]), ([100.0, 180.0], [100.0, 20.0]), ([150.0, 120.0], [30.0, 30.0])] {
            let stroke = dense_arrow(tail, tip, 25.0, 30.0);
            let Some(InkShape::Arrow { a, b, .. }) = recognise(&stroke) else { panic!("{tail:?}->{tip:?}: {:?}", recognise(&stroke)) };
            assert!(dist(a, tail) < 1.0 && dist(b, tip) < 1.0, "{a:?} {b:?} for {tail:?} {tip:?}");
            let mut rev = stroke;
            rev.reverse();
            let Some(InkShape::Arrow { a, b, .. }) = recognise(&rev) else { panic!("head first {tail:?}->{tip:?}: {:?}", recognise(&rev)) };
            assert!(dist(a, tail) < 1.0 && dist(b, tip) < 1.0, "head first {a:?} {b:?}");
        }
        // The documented limits hold on dense strokes too: 5 to 50 % of a 160 pt shaft, 15 to 75 degrees.
        let (tail, tip) = ([20.0, 100.0], [180.0, 100.0]);
        let is_arrow = |l: f32, deg: f32| matches!(recognise(&dense_arrow(tail, tip, l, deg)), Some(InkShape::Arrow { .. }));
        assert!(is_arrow(8.5, 30.0) && is_arrow(8.5, 45.0) && is_arrow(8.5, 17.0) && is_arrow(79.0, 30.0), "lengths");
        assert!(is_arrow(12.0, 30.0) && is_arrow(12.0, 45.0), "small barbs");
        assert!(is_arrow(25.0, 17.0) && is_arrow(25.0, 70.0) && is_arrow(25.0, 73.0), "angles");
        assert!(!is_arrow(6.0, 30.0) && !is_arrow(88.0, 30.0));
        assert!(!is_arrow(25.0, 11.0) && !is_arrow(25.0, 80.0));
        // A dense line with one barb (a hook) is still not an arrow.
        let hook = dense_arrow(tail, tip, 25.0, 30.0);
        assert!(!matches!(recognise(&hook[..186]), Some(InkShape::Arrow { .. })), "{:?}", recognise(&hook[..186]));
    }

    #[test]
    fn densely_sampled_hand_drawn_arrows_and_overshoots_are_arrows() {
        let (tail, tip) = ([20.0, 100.0], [180.0, 100.0]);
        let sym = [(25.0, 30.0), (25.0, 30.0)];
        let dense = |bow: f32, round: bool, barbs: [(f32, f32); 2]| hand_arrow_n(tail, tip, bow, round, barbs, 160, 25);
        let tip_of = |pts: &[[f32; 2]]| match recognise(pts) {
            Some(InkShape::Arrow { b, .. }) => Some(b),
            _ => None,
        };
        for (what, pts) in [
            ("wobble", dense(0.0, false, sym)),
            ("bowed", dense(4.0, false, sym)),
            ("bowed the other way", dense(-4.0, false, sym)),
            ("rounded tip", dense(0.0, true, sym)),
            ("asymmetric", dense(2.0, false, [(20.0, 25.0), (30.0, 40.0)])),
            ("small", dense(0.0, false, [(10.0, 45.0), (10.0, 45.0)])),
            ("wide", dense(0.0, false, [(25.0, 70.0), (25.0, 70.0)])),
        ] {
            let b = tip_of(&pts);
            assert!(b.is_some_and(|b| dist(b, tip) < 2.0), "{what}: {b:?}");
            let mut rev = pts;
            rev.reverse();
            assert!(tip_of(&rev).is_some(), "{what} head first");
        }
        // Back past the tip by 2 pt between the barbs, densely sampled, both ways.
        let barb = |sign: f32| {
            let a = std::f32::consts::PI + sign * 30.0f32.to_radians();
            [tip[0] + 25.0 * a.cos(), tip[1] + 25.0 * a.sin()]
        };
        let over = [tip[0] + 2.0, tip[1]];
        let mut stroke = line(tail, tip, 160);
        stroke.extend(line(tip, barb(1.0), 25));
        stroke.extend(line(barb(1.0), over, 25));
        stroke.extend(line(over, barb(-1.0), 25));
        stroke.push(barb(-1.0));
        let b = tip_of(&stroke);
        assert!(b.is_some_and(|b| dist(b, tip) < 1.0), "overshoot: {b:?}");
        stroke.reverse();
        let b = tip_of(&stroke);
        assert!(b.is_some_and(|b| dist(b, tip) < 1.0), "overshoot head first: {b:?}");
    }

    #[test]
    fn a_non_thin_rectangle_that_retraces_a_side_is_not_a_rectangle() {
        let retraced = [[0.0, 0.0], [80.0, 0.0], [20.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0], [0.0, 0.0]];
        assert_eq!(recognise(&retraced), None, "{:?}", recognise(&retraced));
        let clean = [[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0], [0.0, 0.0]];
        assert!(matches!(recognise(&clean), Some(InkShape::Rectangle { .. })), "{:?}", recognise(&clean));
        // A one-point pen reversal stays within the lap allowance.
        let jitter = [[0.0, 0.0], [50.0, 0.0], [49.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0], [0.0, 0.0]];
        assert!(matches!(recognise(&jitter), Some(InkShape::Rectangle { .. })), "{:?}", recognise(&jitter));
    }

    #[test]
    fn two_lap_outlines_stay_ink() {
        // Two exact laps around a thin rectangle cover the outline but travel twice its perimeter.
        let mut twice_rect = [[0.0, 0.0], [100.0, 0.0], [100.0, 4.0], [0.0, 4.0], [0.0, 0.0]].to_vec();
        twice_rect.extend([[100.0, 0.0], [100.0, 4.0], [0.0, 4.0], [0.0, 0.0]]);
        assert_eq!(recognise(&twice_rect), None, "{:?}", recognise(&twice_rect));
        // Two clockwise laps of a 100 x 4 ellipse subdivide every 5 degrees.
        let twice_ellipse: Vec<[f32; 2]> = (0..=144)
            .map(|i| {
                let a = (i as f32 * 5.0).to_radians();
                [50.0 + 50.0 * a.cos(), 2.0 + 2.0 * a.sin()]
            })
            .collect();
        assert_eq!(recognise(&twice_ellipse), None, "{:?}", recognise(&twice_ellipse));
        // One lap in either direction, with a small closing overlap, still qualifies.
        let overlap_rect = [[0.0, 0.0], [100.0, 0.0], [100.0, 4.0], [0.0, 4.0], [0.0, 0.0], [10.0, 0.0]];
        for stroke in [overlap_rect.to_vec(), overlap_rect.iter().rev().copied().collect()] {
            assert!(matches!(recognise(&stroke), Some(InkShape::Rectangle { .. })), "{:?}", recognise(&stroke));
        }
        let overlap_ellipse: Vec<[f32; 2]> = (0..=74)
            .map(|i| {
                let a = (i as f32 * 5.0).to_radians();
                [50.0 + 50.0 * a.cos(), 2.0 + 2.0 * a.sin()]
            })
            .collect();
        for stroke in [overlap_ellipse.clone(), overlap_ellipse.iter().rev().copied().collect()] {
            assert!(matches!(recognise(&stroke), Some(InkShape::Ellipse { .. })), "{:?}", recognise(&stroke));
        }
    }

    #[test]
    fn a_thin_rectangle_that_retraces_three_sides_is_not_a_rectangle() {
        // Every side is visited and every segment is on the outline, but the fourth side is never
        // drawn: the stroke turns back along the third and retraces the first two.
        let retraced = [[0.0, 0.0], [100.0, 0.0], [100.0, 4.0], [0.0, 4.0], [100.0, 4.0], [100.0, 0.0], [0.0, 0.0]];
        assert!(!matches!(recognise(&retraced), Some(InkShape::Rectangle { .. })), "{:?}", recognise(&retraced));
        // The outline that does draw all four sides, in either direction, still qualifies.
        let outline = [[0.0, 0.0], [100.0, 0.0], [100.0, 4.0], [0.0, 4.0], [0.0, 0.0]];
        for stroke in [outline.to_vec(), outline.iter().rev().copied().collect()] {
            let Some(InkShape::Rectangle { w, h, .. }) = recognise(&stroke) else { panic!("{:?}", recognise(&stroke)) };
            assert!((w - 100.0).abs() < 1e-3 && (h - 4.0).abs() < 1e-3, "{w} {h}");
        }
        // The outline plus two diagonals: all four sides are covered, but the diagonals cut across
        // the interior.
        let diagonal = [[0.0, 0.0], [100.0, 0.0], [100.0, 4.0], [0.0, 4.0], [0.0, 0.0], [100.0, 4.0], [0.0, 0.0]];
        assert!(!matches!(recognise(&diagonal), Some(InkShape::Rectangle { .. })), "{:?}", recognise(&diagonal));
        // Retracing three sides and drawing the fourth separately: every side is covered, but the
        // stroke does not make one lap around the perimeter.
        let scattered = [[0.0, 0.0], [100.0, 0.0], [100.0, 4.0], [0.0, 4.0], [100.0, 4.0], [100.0, 0.0], [0.0, 0.0], [0.0, 4.0], [0.0, 0.0]];
        assert!(!matches!(recognise(&scattered), Some(InkShape::Rectangle { .. })), "{:?}", recognise(&scattered));
        // A displaced midpoint within the side tolerance hides segments that cut across the box;
        // neither the thin fast path nor the upright polygon fallback may call it a rectangle.
        let crossing = [[0.0, 0.0], [100.0, 0.0], [100.0, 4.0], [50.0, 1.5], [0.0, 4.0], [0.0, 0.0]];
        assert_eq!(recognise(&crossing), None, "{:?}", recognise(&crossing));
        // A 60-point reversal cancels itself in net progress, but not in backward displacement.
        let reversing = [[0.0, 0.0], [80.0, 0.0], [20.0, 0.0], [100.0, 0.0], [100.0, 4.0], [0.0, 4.0], [0.0, 0.0]];
        assert!(!matches!(recognise(&reversing), Some(InkShape::Rectangle { .. })), "{:?}", recognise(&reversing));
        // A reversal at the start plus an eight-point gap on the first side: gross forward travel is
        // 208, but net progress is only 200, so the outline is incomplete.
        let gapped = [[8.0, 0.0], [16.0, 0.0], [8.0, 0.0], [100.0, 0.0], [100.0, 4.0], [0.0, 4.0], [0.0, 0.0]];
        assert!(!matches!(recognise(&gapped), Some(InkShape::Rectangle { .. })), "{:?}", recognise(&gapped));
        // A shallow V whose midpoint is inside the point tolerance but whose segments cut the box:
        // 10.02 keeps the thin guard enabled at the 1/10 diagonal boundary.
        let v = [[0.0, 0.0], [100.0, 0.0], [100.0, 10.02], [50.0, 5.1], [0.0, 10.02], [0.0, 0.0]];
        assert_eq!(recognise(&v), None, "{:?}", recognise(&v));
    }

    #[test]
    fn a_thin_rotated_quadrilateral_is_checked_in_its_own_frame() {
        // A 100 x 4 rectangle rotated about 1.15 degrees still passes `upright`, but its stroke does
        // not follow the axis-aligned bounding box. Valid in its fitted frame, it stays a Polygon;
        // when the fitted outline is crossed or retraced it stays ink.
        let rotated = [[0.0, 0.0], [100.0, 2.0], [99.92, 6.0], [-0.08, 4.0], [0.0, 0.0]];
        let Some(InkShape::Polygon(c)) = recognise(&rotated) else { panic!("{:?}", recognise(&rotated)) };
        assert_eq!(c.len(), 4, "{c:?}");
        // A slightly skewed four-corner outline is valid in its fitted frame even though one side
        // crosses its axis-aligned box.
        let skewed = [[0.0, 0.0], [100.0, 2.0], [99.92, 6.0], [-0.08, 8.0], [0.0, 0.0]];
        assert!(recognise(&skewed).is_some(), "{:?}", recognise(&skewed));
        // A bulge outside the fitted outline is refused even though simplification drops it.
        let bulged = [[0.0, 0.0], [40.0, -2.0], [100.0, 2.0], [99.92, 6.0], [-0.08, 4.0], [0.0, 0.0]];
        assert_eq!(recognise(&bulged), None, "{:?}", recognise(&bulged));
        let clean = [[0.0, 0.0], [100.0, 0.0], [100.0, 4.0], [0.0, 4.0], [0.0, 0.0]];
        assert!(matches!(recognise(&clean), Some(InkShape::Rectangle { .. })), "{:?}", recognise(&clean));
        // A 5-degree rotation pushes the box height over the diagonal gate; the side ratio still
        // enables validation, so the crossing stays ink while the clean outline remains a shape.
        let a = 5f32.to_radians();
        let rotate = |[x, y]: [f32; 2]| [x * a.cos() - y * a.sin(), x * a.sin() + y * a.cos()];
        let crossing: Vec<[f32; 2]> = [[0.0, 0.0], [100.0, 0.0], [100.0, 4.0], [50.0, 1.5], [0.0, 4.0], [0.0, 0.0]].into_iter().map(rotate).collect();
        assert_eq!(recognise(&crossing), None, "{:?}", recognise(&crossing));
        let outline: Vec<[f32; 2]> = [[0.0, 0.0], [100.0, 0.0], [100.0, 4.0], [0.0, 4.0], [0.0, 0.0]].into_iter().map(rotate).collect();
        assert!(recognise(&outline).is_some(), "{:?}", recognise(&outline));
        // Translated far from the origin, the ring's orientation must not cancel to zero.
        let translated = [[131072.0, 131072.0], [131172.0, 131074.0], [131172.0, 131078.0], [131072.0, 131076.0], [131072.0, 131072.0]];
        let origin = [[0.0, 0.0], [100.0, 2.0], [100.0, 6.0], [0.0, 4.0], [0.0, 0.0]];
        for outline in [&translated[..], &origin[..]] {
            assert!(matches!(recognise(outline), Some(InkShape::Polygon(_))), "{:?}", recognise(outline));
        }
        // At 45 degrees the axis-aligned box is nearly square, so the side-ratio gate must still
        // validate the fitted rectangle: the crossing stays ink and the clean outline stays a Polygon.
        let a45 = 45f32.to_radians();
        let rotate45 = |[x, y]: [f32; 2]| [x * a45.cos() - y * a45.sin(), x * a45.sin() + y * a45.cos()];
        let crossing45: Vec<[f32; 2]> =
            [[0.0, 0.0], [100.0, 0.0], [100.0, 4.0], [50.0, 1.5], [0.0, 4.0], [0.0, 0.0]].into_iter().map(rotate45).collect();
        assert_eq!(recognise(&crossing45), None, "{:?}", recognise(&crossing45));
        let outline45: Vec<[f32; 2]> = [[0.0, 0.0], [100.0, 0.0], [100.0, 4.0], [0.0, 4.0], [0.0, 0.0]].into_iter().map(rotate45).collect();
        assert!(matches!(recognise(&outline45), Some(InkShape::Polygon(_))), "{:?}", recognise(&outline45));
    }

    #[test]
    fn a_dense_return_does_not_crowd_the_arrow_tip_out_of_the_candidates() {
        // The first barb returns along the shaft past the tip by two points. With 65 return
        // samples the candidate budget used to keep only the return, dropping the real tip.
        for n in [21, 65] {
            let mut arrow = vec![[0.0, 0.0], [100.0, 0.0], [95.0, -5.0]];
            arrow.extend((1..=n).map(|k| [100.0 + 2.0 * k as f32 / n as f32, 0.0]));
            arrow.push([95.0, 5.0]);
            let Some(InkShape::Arrow { b, .. }) = recognise(&arrow) else { panic!("{n}: {:?}", recognise(&arrow)) };
            assert_eq!(b, [100.0, 0.0], "{n}");
        }
    }

    #[test]
    fn return_jitter_does_not_crowd_the_arrow_tip_out_of_the_candidates() {
        // 65 jittered peaks on the 1.5-point return to the tip: grouping them as one excursion
        // keeps the pre-barb tip at [100,0] in the budget.
        let mut arrow = vec![[0.0, 0.0], [100.0, 0.0], [95.0, -5.0]];
        for _ in 0..65 {
            arrow.push([101.0, 0.0]);
            arrow.push([101.5, 0.0]);
        }
        arrow.push([95.0, 5.0]);
        let Some(InkShape::Arrow { b, .. }) = recognise(&arrow) else { panic!("{:?}", recognise(&arrow)) };
        assert_eq!(b, [100.0, 0.0]);
    }

    #[test]
    fn a_barb_that_retraces_along_its_own_leg_is_not_an_arrow() {
        // The first barb goes out to 80,-20, back to 90,-10 and out again before the return: the
        // retrace stays on the fitted outgoing segment but is not a straight barb.
        let retraced = [[0.0, 0.0], [100.0, 0.0], [80.0, -20.0], [90.0, -10.0], [80.0, -20.0], [100.0, 0.0], [80.0, 20.0]];
        assert!(!matches!(recognise(&retraced), Some(InkShape::Arrow { .. })), "{:?}", recognise(&retraced));
    }

    #[test]
    fn a_barb_return_is_fitted_against_its_own_segment() {
        // The point added before the return overshoot lies on the straight return from the barb
        // end, not on the outgoing barb; it must not be measured against the outgoing segment.
        let plain = [[0.0, 0.0], [100.0, 0.0], [97.9, -7.7], [102.75, 0.0], [97.9, 7.7]];
        assert!(matches!(recognise(&plain), Some(InkShape::Arrow { .. })), "{:?}", recognise(&plain));
        let with_return = [[0.0, 0.0], [100.0, 0.0], [97.9, -7.7], [100.9555, -2.849], [102.75, 0.0], [97.9, 7.7]];
        assert!(matches!(recognise(&with_return), Some(InkShape::Arrow { .. })), "{:?}", recognise(&with_return));
    }

    #[test]
    fn an_ellipse_segment_cutting_deep_inside_is_not_an_ellipse() {
        // A sparse segment can pass between two acceptable endpoints and midpoints while cutting
        // more than a quarter radius inside the ellipse.
        let sample = |r: f32, deg: f32| {
            let a = deg.to_radians();
            [50.0 + 50.0 * r * a.cos(), 2.0 + 2.0 * r * a.sin()]
        };
        let mut stroke = vec![sample(1.0, 0.0), sample(0.76, -25.0), sample(1.2, 55.0)];
        // 0.125 is exact in binary, so the step count reproduces the same degrees as an
        // accumulating float loop without comparing floats in the loop condition.
        let steps = ((360.0f32 - 56.0) / 0.125).round() as usize;
        for step in 0..=steps {
            stroke.push(sample(1.0, 56.0 + step as f32 * 0.125));
        }
        assert!(!matches!(recognise(&stroke), Some(InkShape::Ellipse { .. })), "{:?}", recognise(&stroke));
    }

    #[test]
    fn a_spur_off_an_ellipse_is_not_an_ellipse() {
        let ellipse = |n: usize| -> Vec<[f32; 2]> {
            (0..n).map(|i| i as f32 / n as f32 * std::f32::consts::TAU).map(|a| [50.0 + 50.0 * a.cos(), 2.0 + 2.0 * a.sin()]).collect()
        };
        // A 50 x 2 ellipse with 1,024 samples: the clean stroke is an ellipse, but a 40-point
        // spur to the centre line before it is a local deviation the radius RMS averages away.
        let clean = ellipse(1024);
        assert!(matches!(recognise(&clean), Some(InkShape::Ellipse { .. })), "{:?}", recognise(&clean));
        let mut spurred = vec![[100.0, 2.0], [60.0, 2.0], [100.0, 2.0]];
        spurred.extend(ellipse(1024));
        assert!(!matches!(recognise(&spurred), Some(InkShape::Ellipse { .. })), "{:?}", recognise(&spurred));
        // The same spur spread over several samples, before 2,048 ellipse samples: no single
        // neighbour stands out, but the spur strays far from the ellipse.
        let mut spanned = vec![[100.0, 2.0], [90.0, 2.0], [82.5, 2.0], [70.0, 2.0], [60.0, 2.0], [70.0, 2.0], [82.5, 2.0], [90.0, 2.0]];
        spanned.extend(ellipse(2048));
        assert!(!matches!(recognise(&spanned), Some(InkShape::Ellipse { .. })), "{:?}", recognise(&spanned));
        // A gently wobbled round outline is still an ellipse.
        let wobbled: Vec<[f32; 2]> = (0..=64)
            .map(|i| {
                let a = i as f32 / 64.0 * std::f32::consts::TAU;
                let r = 50.0 * (1.0 + 0.01 * (i as f32 * 0.7).sin());
                [50.0 + r * a.cos(), 50.0 + r * a.sin()]
            })
            .collect();
        assert!(matches!(recognise(&wobbled), Some(InkShape::Ellipse { .. })), "{:?}", recognise(&wobbled));
    }

    #[test]
    fn shaft_jitter_does_not_fill_the_arrow_tip_budget() {
        // 65 one-tenth-point reversals before the head: the real tip is the farthest reach and
        // must survive the 64-candidate budget in either direction.
        let mut stroke = vec![[0.0, 0.0]];
        for k in 1..=65 {
            stroke.push([k as f32, 0.0]);
            stroke.push([k as f32 - 0.1, 0.0]);
        }
        stroke.extend([[100.0, 0.0], [80.0, -20.0], [100.0, 0.0], [80.0, 20.0]]);
        let Some(InkShape::Arrow { b, .. }) = recognise(&stroke) else { panic!("{:?}", recognise(&stroke)) };
        assert_eq!(b, [100.0, 0.0]);
        stroke.reverse();
        assert!(matches!(recognise(&stroke), Some(InkShape::Arrow { .. })), "{:?}", recognise(&stroke));
    }

    #[test]
    fn a_hook_after_the_last_barb_is_not_an_arrow() {
        // The final 20-point segment after the barb end never returns to the tip, so it cannot be
        // the return leg of the second barb.
        let hooked = [[0.0, 0.0], [100.0, 0.0], [80.0, -20.0], [100.0, 0.0], [80.0, 20.0], [100.0, 20.0]];
        assert!(!matches!(recognise(&hooked), Some(InkShape::Arrow { .. })), "{:?}", recognise(&hooked));
        // The same head ending at the second barb is still an arrow.
        let arrow = [[0.0, 0.0], [100.0, 0.0], [80.0, -20.0], [100.0, 0.0], [80.0, 20.0]];
        assert!(matches!(recognise(&arrow), Some(InkShape::Arrow { .. })), "{:?}", recognise(&arrow));
        // A large reversal inside the return zone between the barbs is not a return to the tip.
        let detour = [[0.0, 0.0], [100.0, 0.0], [80.0, -20.0], [100.0, 0.0], [106.0, 0.0], [94.0, 0.0], [100.0, 0.0], [80.0, 20.0]];
        assert!(!matches!(recognise(&detour), Some(InkShape::Arrow { .. })), "{:?}", recognise(&detour));
        // Sampling the same reversal every point along the shaft does not hide it.
        let mut fine = vec![[0.0, 0.0], [100.0, 0.0], [80.0, -20.0], [100.0, 0.0]];
        fine.extend((101..=106).map(|x| [x as f32, 0.0]));
        fine.extend((94..106).rev().map(|x| [x as f32, 0.0]));
        fine.extend((95..=100).map(|x| [x as f32, 0.0]));
        fine.push([80.0, 20.0]);
        assert!(!matches!(recognise(&fine), Some(InkShape::Arrow { .. })), "{:?}", recognise(&fine));
        // A sub-point correction before the second barb is not a large reversal.
        let corrected = [[0.0, 0.0], [100.0, 0.0], [80.0, -20.0], [106.0, 0.0], [94.0, 0.0], [94.01, 0.0], [80.0, 20.0]];
        assert!(matches!(recognise(&corrected), Some(InkShape::Arrow { .. })), "{:?}", recognise(&corrected));
        let initial_correction = [[0.0, 0.0], [100.0, 0.0], [80.0, -20.0], [106.0, 0.0], [106.01, 0.0], [94.0, 0.0], [80.0, 20.0]];
        assert!(matches!(recognise(&initial_correction), Some(InkShape::Arrow { .. })), "{:?}", recognise(&initial_correction));
    }

    #[test]
    fn a_straight_return_overshoot_into_the_second_barb_is_an_arrow() {
        let sparse = [[0.0, 0.0], [20.0, 0.0], [12.482459, -2.736161], [21.9, 0.0], [12.482459, 2.736161]];
        let sampled =
            [[0.0, 0.0], [20.0, 0.0], [12.482459, -2.736161], [21.9, 0.0], [21.805824, 0.02736161], [18.41551, 1.0123795], [12.482459, 2.736161]];
        assert!(matches!(recognise(&sparse), Some(InkShape::Arrow { .. })), "{:?}", recognise(&sparse));
        assert!(matches!(recognise(&sampled), Some(InkShape::Arrow { .. })), "{:?}", recognise(&sampled));
    }

    #[test]
    fn an_overshoot_before_the_second_barb_is_an_arrow_at_any_sampling_density() {
        // The return leg overshoots the tip and leaves for the second barb from there. The same
        // stroke with a sample on that leg must still be recognised as an arrow.
        let sparse = [[0.0, 0.0], [100.0, 0.0], [80.0, -20.0], [94.0, 0.0], [106.0, 0.0], [80.0, 20.0]];
        let dense = [[0.0, 0.0], [100.0, 0.0], [80.0, -20.0], [94.0, 0.0], [106.0, 0.0], [102.0, 3.076923], [80.0, 20.0]];
        assert!(matches!(recognise(&sparse), Some(InkShape::Arrow { .. })), "{:?}", recognise(&sparse));
        assert!(matches!(recognise(&dense), Some(InkShape::Arrow { .. })), "{:?}", recognise(&dense));
    }

    #[test]
    fn a_turn_at_the_closing_point_is_still_a_detour() {
        // The barb's return leg overshoots the tip to [106,0], and the pen then turns back through
        // the tip to [94,0] and returns to [100,0]: a 12-point reversal at the closing point. The
        // same stroke with a sample on the incoming segment must behave the same way.
        let turn = [[0.0, 0.0], [100.0, 0.0], [80.0, -20.0], [106.0, 0.0], [94.0, 0.0], [100.0, 0.0], [80.0, 20.0]];
        let sampled = [[0.0, 0.0], [100.0, 0.0], [80.0, -20.0], [99.5, -5.0], [106.0, 0.0], [94.0, 0.0], [100.0, 0.0], [80.0, 20.0]];
        assert!(!matches!(recognise(&turn), Some(InkShape::Arrow { .. })), "{:?}", recognise(&turn));
        assert!(!matches!(recognise(&sampled), Some(InkShape::Arrow { .. })), "{:?}", recognise(&sampled));
    }

    #[test]
    fn a_detour_after_the_second_barb_is_not_an_arrow() {
        // The head is complete, then the pen returns to the tip and loops out past it and back: the
        // same 12-point detour that is rejected between the barbs.
        let after = [[0.0, 0.0], [100.0, 0.0], [80.0, -20.0], [100.0, 0.0], [80.0, 20.0], [100.0, 0.0], [106.0, 0.0], [94.0, 0.0], [100.0, 0.0]];
        assert!(!matches!(recognise(&after), Some(InkShape::Arrow { .. })), "{:?}", recognise(&after));
        // A closing return to the tip and a sub-point correction after it are still an arrow.
        let closing = [[0.0, 0.0], [100.0, 0.0], [80.0, -20.0], [100.0, 0.0], [80.0, 20.0], [100.0, 0.0]];
        assert!(matches!(recognise(&closing), Some(InkShape::Arrow { .. })), "{:?}", recognise(&closing));
        let wobble = [[0.0, 0.0], [100.0, 0.0], [80.0, -20.0], [100.0, 0.0], [80.0, 20.0], [100.0, 0.0], [99.0, 0.0]];
        assert!(matches!(recognise(&wobble), Some(InkShape::Arrow { .. })), "{:?}", recognise(&wobble));
    }

    #[test]
    fn a_line_that_doubles_back_along_its_chord_is_not_a_line() {
        // The pen travels 900 points, back 70 toward the start and on to the far end: the gap and
        // length ratios admit it, the backward progress does not.
        let reversing = [[0.0, 0.0], [900.0, 0.0], [830.0, 0.0], [1000.0, 0.0]];
        assert!(!matches!(recognise(&reversing), Some(InkShape::Line { .. })), "{:?}", recognise(&reversing));
        // A small correction on the way stays inside the allowance and is still a line.
        let corrected = [[0.0, 0.0], [900.0, 0.0], [880.0, 0.0], [1000.0, 0.0]];
        assert!(matches!(recognise(&corrected), Some(InkShape::Line { .. })), "{:?}", recognise(&corrected));
    }

    #[test]
    fn a_shaft_that_reverses_along_its_chord_is_not_an_arrow() {
        // Every sample is on the chord, but the pen travels 260 points along a 100-point shaft:
        // 90 forward, 80 back, then forward again before the head.
        let reversing = [[0.0, 0.0], [90.0, 0.0], [10.0, 0.0], [100.0, 0.0], [80.0, -20.0], [100.0, 0.0], [80.0, 20.0]];
        assert!(!matches!(recognise(&reversing), Some(InkShape::Arrow { .. })), "{:?}", recognise(&reversing));
    }

    #[test]
    fn strokes_over_the_point_bound_stay_ink_instead_of_being_classified_from_a_prefix() {
        // One point per unit along a straight line: the bound's worth is a line, one more point
        // makes the stroke longer than the recogniser looks at, so it stays ink rather than
        // being classified from the points that fitted.
        let line = |n: usize| -> Vec<[f32; 2]> { (0..n).map(|i| [i as f32, 0.0]).collect() };
        assert!(matches!(recognise(&line(MAX_POINTS)), Some(InkShape::Line { .. })));
        assert_eq!(recognise(&line(MAX_POINTS + 1)), None);
        // Points the recogniser cannot use are not counted: junk around a stroke within the
        // bound does not push it over, and neither do repeated stops.
        let mut padded = line(MAX_POINTS);
        padded.extend(std::iter::repeat_n([f32::NAN, 0.0], MAX_POINTS));
        padded.push([f32::INFINITY, 3.0]);
        assert!(matches!(recognise(&padded), Some(InkShape::Line { .. })));
        let doubled: Vec<[f32; 2]> = line(MAX_POINTS).into_iter().flat_map(|q| [q, q]).collect();
        assert!(matches!(recognise(&doubled), Some(InkShape::Line { .. })));
    }
}
