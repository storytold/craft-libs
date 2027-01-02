//! Offset Path and Outline Stroke.

use craft_geom::{FillRule, PathData, SubPath};
use kurbo::{BezPath, PathEl, Stroke, StrokeOpts};

pub use kurbo::{Cap, Join};

use linesweeper::topology::{ContourIdx, Contours};

use crate::PathOpsError;
use crate::addons::cleanup::{merge_duplicate_anchors, remove_collinear_anchors};
use crate::boolean::{Arrangement, DEFAULT_PRECISION, Tidy, all_contours_to_path, contours_to_path, fill_bezpath, normalize_stroke_outline};
use crate::scanline::crossings;

mod stroked;

use stroked::Stroked;

/// Flattening/fit tolerance handed to kurbo's stroker.
const STROKE_TOL: f64 = 1e-3;

/// Most overlapping segment pairs allowed for planar arrangement in offset path: 524,288 (1 << 19).
///
/// Rationale:
/// - The global boolean sweep cap is `MAX_SEGMENT_PAIRS = 1 << 22` (4,194,304 pairs).
/// - An offset operation decomposes paths into outer rings, inner/fill boundaries, and open
///   subpath strokes. When applied to multi-copy transformations (e.g. 25–50 copies in #4145),
///   these parallel strokes create dense self- and cross-intersections where pairwise bounding-box
///   overlaps scale quadratically with the number of segments.
/// - At 1 << 19 (524,288 segment pairs), the planar sweep memory usage is bounded to tens of MBs
///   and completes within ~100 ms on typical CPUs, preventing exponential allocation spikes and
///   application hangs while still generously accommodating legitimate complex artwork.
pub const MAX_OFFSET_SEGMENT_PAIRS: usize = 1 << 19;

/// Drop exactly collinear and coincident straight spine vertices before stroking (#3446).
/// Approximate simplification can change the tangent at a cap or join, moving the painted
/// outline even when the spine barely changes.
fn compact_stroke_spine(bp: &BezPath) -> BezPath {
    let mut path = PathData::from_bezpath(bp);
    for sp in &mut path.subpaths {
        if sp.anchors.iter().all(|a| a.h_in == a.p && a.h_out == a.p) {
            merge_duplicate_anchors(sp, 0.0);
        }
        remove_collinear_anchors(sp, 0.0);
    }
    path.to_bezpath()
}

fn stroke_bez(bp: &BezPath, width: f64, cap: Cap, join: Join, miter_limit: f64) -> BezPath {
    let spine = compact_stroke_spine(bp);
    let style = Stroke::new(width).with_join(join).with_caps(cap).with_miter_limit(miter_limit.max(1.0));
    let stroke = |bp: &BezPath| kurbo::stroke(bp.iter(), &style, &StrokeOpts::default(), STROKE_TOL);
    let mut out = stroke(&spine);
    // The stroker can return NaN points for a cubic with a handle on its anchor, where the curve
    // has no speed (#10760). Only then, stroke again with such handles moved slightly off.
    for step in HANDLE_NUDGES {
        if out.is_finite() {
            break;
        }
        out = stroke(&nudge_handles(&spine, step));
    }
    close_all(&out)
}

/// Distances, tried in turn, that [`stroke_bez`] moves a handle off its anchor.
const HANDLE_NUDGES: [f64; 3] = [1e-6, 1e-5, 1e-4];

/// `bp` with each cubic handle closer than `step` to its anchor moved `step` away from it.
fn nudge_handles(bp: &BezPath, step: f64) -> BezPath {
    let mut out = BezPath::new();
    let (mut start, mut last) = (kurbo::Point::ZERO, kurbo::Point::ZERO);
    for &el in bp.elements() {
        match el {
            PathEl::MoveTo(p) => {
                (start, last) = (p, p);
                out.push(el);
            }
            PathEl::LineTo(p) | PathEl::QuadTo(_, p) => {
                last = p;
                out.push(el);
            }
            PathEl::CurveTo(c1, c2, p) => {
                out.curve_to(off_anchor(last, c1, [c2, p], step), off_anchor(p, c2, [c1, last], step), p);
                last = p;
            }
            PathEl::ClosePath => {
                last = start;
                out.push(el);
            }
        }
    }
    out
}

/// `handle`, or when it is closer than `step` to `anchor`, a point `step` from `anchor`: in the
/// handle's own direction when kurbo takes the tangent from it, else towards the first of `toward`
/// that lies farther away, which is where kurbo takes the tangent from then.
fn off_anchor(anchor: kurbo::Point, handle: kurbo::Point, toward: [kurbo::Point; 2], step: f64) -> kurbo::Point {
    let own = handle - anchor;
    if own.hypot() >= step {
        return handle;
    }
    // The squared length above which kurbo takes a tangent from a handle.
    if own.hypot2() > 1e-12 {
        return anchor + own.normalize() * step;
    }
    toward.into_iter().find(|t| t.distance(anchor) > step).map_or(handle, |t| anchor + (t - anchor).normalize() * step)
}

/// Like [`stroke_bez`] but without [`compact_stroke_spine`] (regression baseline in unit tests).
#[cfg(test)]
fn stroke_bez_without_spine_compact(bp: &BezPath, width: f64, cap: Cap, join: Join, miter_limit: f64) -> BezPath {
    let style = Stroke::new(width).with_join(join).with_caps(cap).with_miter_limit(miter_limit.max(1.0));
    close_all(&kurbo::stroke(bp.iter(), &style, &StrokeOpts::default(), STROKE_TOL))
}

/// `bp` with a `ClosePath` at the end of every subpath, such as the outline of an open path, which
/// kurbo's stroker may leave without one. A path built with `extend` can lack the first
/// `MoveTo`: it starts at the end of its first segment, as in [`BezPath::segments`], and a
/// `ClosePath` before that, on which `segments` panics, is left out.
pub(crate) fn close_all(bp: &BezPath) -> BezPath {
    let mut out = BezPath::new();
    let mut open = false;
    for el in bp.iter() {
        if out.elements().is_empty() && !matches!(el, PathEl::MoveTo(_)) {
            let Some(start) = el.end_point() else {
                continue;
            };
            out.move_to(start);
        }
        match el {
            PathEl::MoveTo(_) => {
                if open {
                    out.close_path();
                }
                open = true;
            }
            PathEl::ClosePath => open = false,
            // Drawn after a `ClosePath`, these start another subpath at the same point.
            PathEl::LineTo(_) | PathEl::QuadTo(..) | PathEl::CurveTo(..) => open = true,
        }
        out.push(el);
    }
    if open {
        out.close_path();
    }
    out
}

/// Object → Path → Outline Stroke: the filled area painted by stroking `path` with `width`.
/// Overlaps produced by the stroker are removed, so the result is a clean compound path.
/// Returns an empty path if the width is not a finite positive number or the outline is too complex to sweep.
pub fn outline_stroke(path: &PathData, width: f64, cap: Cap, join: Join, miter_limit: f64) -> PathData {
    outline_stroke_or_refusal(path, width, cap, join, miter_limit).unwrap_or_default()
}

/// [`outline_stroke`], or why the outline could not be swept. Empty for an empty path and for a
/// width of zero or less.
pub(crate) fn outline_stroke_or_refusal(path: &PathData, width: f64, cap: Cap, join: Join, miter_limit: f64) -> Result<PathData, PathOpsError> {
    if !width.is_finite() {
        return Err(PathOpsError::NonFinite);
    }
    if width <= 0.0 || path.is_empty() {
        return Ok(PathData::default());
    }
    try_stroke_region(&[stroke_bez(&path.to_bezpath(), width, cap, join, miter_limit)])
}

/// The area covered by one stroke outline whose subpaths are closed, as one clean path. `drawn` are the
/// outlines it is made from.
fn one_outline_region<'a>(outline: &BezPath, drawn: impl IntoIterator<Item = &'a BezPath>) -> Result<PathData, PathOpsError> {
    if outline.elements().is_empty() {
        return Ok(PathData::default());
    }
    normalize_stroke_outline(outline).map(|c| all_contours_to_path(&c, &Tidy::free_along(DEFAULT_PRECISION, drawn)))
}

/// The area covered by stroke outlines (each filled with the non-zero rule, open subpaths
/// closed) as one clean path: overlaps removed and the stroker's pieces refitted.
/// Where a stroke turns tightly, slivers of its outline are wound the other way than the rest. Those no
/// wider than twice [`DEFAULT_PRECISION`] can count as covered where they cancel another part.
/// Leaves out an outline that cannot be swept, and returns an empty path if the outlines together
/// cannot be swept. [`try_stroke_region`] returns an error in both cases.
pub fn stroke_region(outlines: &[BezPath]) -> PathData {
    region_of_outlines(outlines, |_| Ok(())).unwrap_or_default()
}

/// [`stroke_region`], or the first error: a coordinate that is not finite, or an outline that
/// cannot be swept, on its own or together with the others. An empty path means that the outlines
/// cover no area or only slivers: parts with a mean width (twice the area divided by the perimeter)
/// below [`DEFAULT_PRECISION`] or, at very large coordinates, below the tolerance of the sweep.
pub fn try_stroke_region(outlines: &[BezPath]) -> Result<PathData, PathOpsError> {
    region_of_outlines(outlines, Err)
}

/// The area covered by `outlines`. When there are several, `refused` gets the error of each one
/// that cannot be swept on its own, and leaves that outline out by returning `Ok`.
fn region_of_outlines(outlines: &[BezPath], refused: impl Fn(PathOpsError) -> Result<(), PathOpsError>) -> Result<PathData, PathOpsError> {
    let closed = closed_outlines(outlines);
    match crate::sweep_axis::turned_outlines(&closed) {
        Some(turned) => region_of_closed(&turned, refused).map(crate::sweep_axis::unturn),
        None => region_of_closed(&closed, refused),
    }
}

/// `outlines` with every subpath closed, without the empty ones.
fn closed_outlines(outlines: &[BezPath]) -> Vec<BezPath> {
    outlines.iter().map(close_all).filter(|o| !o.elements().is_empty()).collect()
}

/// [`region_of_outlines`] with the sweep run on the [`closed_outlines`] `parts` as they are.
fn region_of_closed(parts: &[BezPath], refused: impl Fn(PathOpsError) -> Result<(), PathOpsError>) -> Result<PathData, PathOpsError> {
    if let [one] = parts {
        return one_outline_region(one, parts);
    }
    // Each outline is normalised on its own first: a hollow arrowhead may wind against the line
    // it overlaps, and the raw windings would cancel there under the non-zero rule.
    let mut all = BezPath::new();
    let mut drawn = Vec::new();
    for p in parts {
        match normalize_stroke_outline(p) {
            Ok(c) => {
                drawn.push(p);
                for ct in c.contours() {
                    all.extend(ct.path.iter());
                }
            }
            Err(e) => refused(e)?,
        }
    }
    one_outline_region(&all, drawn)
}

/// [`stroke_region`] with the sweep run on `outlines` as they are, for comparison in tests.
#[cfg(test)]
pub(crate) fn stroke_region_upright(outlines: &[BezPath]) -> PathData {
    region_of_closed(&closed_outlines(outlines), |_| Ok(())).unwrap_or_default()
}

/// Validate that all anchor coordinates and control handles of `path` are finite.
fn path_is_finite(path: &PathData) -> bool {
    path.subpaths.iter().all(|sp| {
        sp.anchors.iter().all(|a| {
            a.p.x.is_finite() && a.p.y.is_finite() && a.h_in.x.is_finite() && a.h_in.y.is_finite() && a.h_out.x.is_finite() && a.h_out.y.is_finite()
        })
    })
}

/// Fallible [`offset_path`] that returns an error when the input is non-finite or exceeds
/// the complexity bound ([`MAX_OFFSET_SEGMENT_PAIRS`]), or when planar arrangement fails or gives
/// winding numbers that contradict each other around a point.
pub fn try_offset_path(path: &PathData, delta: f64, join: Join, miter_limit: f64) -> Result<PathData, PathOpsError> {
    offset_with_check(path, delta, join, miter_limit, |part| {
        let bp = part.to_bezpath();
        let src = std::cell::LazyCell::new(move || SegmentTree::new(boxed_segments(&bp)));
        move |p, r| any_within(&src, p, r)
    })
}

/// [`try_offset_path`] with `within_of(part)`, the test of whether some segment of `part` lies
/// closer than a radius to a point.
fn offset_with_check<W: Fn(kurbo::Point, f64) -> bool>(
    path: &PathData,
    delta: f64,
    join: Join,
    miter_limit: f64,
    within_of: impl Fn(&PathData) -> W,
) -> Result<PathData, PathOpsError> {
    if !delta.is_finite() || !path_is_finite(path) {
        return Err(PathOpsError::NonFinite);
    }
    // An inset keeps only faces inside the closed fill, so it would drop the outline of every
    // open subpath (#6427). Inset the closed subpaths, outline the open ones as a positive offset
    // does, and unite the two.
    if delta < 0.0 && path.subpaths.iter().any(|s| s.anchors.len() > 1 && !close_if_ends_meet(s).closed) {
        let (closed, open): (Vec<SubPath>, Vec<SubPath>) = path.subpaths.iter().cloned().partition(|s| close_if_ends_meet(s).closed);
        let (closed, open) = (PathData::new(closed), PathData::new(open));
        let inset = offset_region(&closed, delta, join, miter_limit, within_of(&closed))?;
        let outline = offset_region(&open, -delta, join, miter_limit, within_of(&open))?;
        if inset.is_empty() {
            return Ok(outline);
        }
        return crate::boolean::try_unite_all_budgeted(
            &[(&inset, FillRule::NonZero), (&outline, FillRule::NonZero)],
            DEFAULT_PRECISION,
            MAX_OFFSET_SEGMENT_PAIRS,
        );
    }
    offset_region(path, delta, join, miter_limit, within_of(path))
}

/// [`offset_with_check`] of a finite `path` with the `within` test of its own segments. `within`
/// alone tells whether a round join and cap would cover a point; [`Stroked`] settles the others.
fn offset_region(
    path: &PathData,
    delta: f64,
    join: Join,
    miter_limit: f64,
    within: impl Fn(kurbo::Point, f64) -> bool,
) -> Result<PathData, PathOpsError> {
    if path.is_empty() {
        return Ok(PathData::default());
    }
    let (closed, open): (Vec<SubPath>, Vec<SubPath>) =
        path.subpaths.iter().map(close_if_ends_meet).filter(|s| s.anchors.len() > 1).partition(|s| s.closed);
    let (closed, open) = (PathData::new(closed), PathData::new(open));
    let d = delta.abs();
    let fill = fill_bezpath(&closed);
    let ring = if d > 0.0 { stroke_bez(&closed.to_bezpath(), 2.0 * d, Cap::Butt, join, miter_limit) } else { BezPath::new() };
    let open_bp = if d > 0.0 && !open.is_empty() { stroke_bez(&open.to_bezpath(), 2.0 * d, Cap::Butt, join, miter_limit) } else { BezPath::new() };
    let parts = vec![fill, ring, open_bp];
    let all_round = matches!(join, Join::Round) && open.is_empty();
    let stroked = std::cell::LazyCell::new(|| Stroked::new(closed.subpaths.iter().chain(&open.subpaths), join, miter_limit));
    let covered = |p: kurbo::Point, r: f64| within(p, r) && (all_round || stroked.covers(p, r));
    match crate::sweep_axis::turned_outlines(&parts) {
        Some(turned) => offset_faces(turned, delta, |p, r| covered(crate::sweep_axis::unturn_point(p), r)).map(crate::sweep_axis::unturn),
        None => offset_faces(parts, delta, covered),
    }
}

/// The faces of the offset by `delta` from `parts` (the closed fill, the ring stroked around it and
/// the stroke of the open subpaths, in that order), less the spurious ones. `covered(p, r)` tells
/// whether the stroke that reaches `r` to each side of the path covers `p`.
fn offset_faces(parts: Vec<BezPath>, delta: f64, covered: impl Fn(kurbo::Point, f64) -> bool) -> Result<PathData, PathOpsError> {
    let d = delta.abs();
    let arr = Arrangement::new_budgeted(parts.into_iter().map(|p| (p, FillRule::NonZero)).collect(), MAX_OFFSET_SEGMENT_PAIRS)?;
    let c = if delta >= 0.0 { arr.contours_covering(|c| !c.is_empty()) } else { arr.contours_covering(|c| c.contains(&0) && !c.contains(&1)) }?;
    // When `d` exceeds a curvature radius the stroker's inner offset inverts and its loops cancel
    // winding, leaving faces uncovered that the stroke of each segment and join does cover. Every
    // face of the true offset is bounded by arrangement edges, so a contour is spurious iff a point
    // deep inside it is covered: holes when growing, islands when insetting. Being closer than `d`
    // to the path is not enough, since a bevel leaves such points at a corner (vectorcraft#14834).
    // The point is taken inside the face the contour bounds, its children cut out: a point inside
    // the outer boundary alone may fall in a counter, next to the path, and drop a true island
    // (vectorcraft#12686).
    let drop_outer = delta < 0.0;
    let contours: Vec<_> = c.contours().collect();
    let mut children = vec![Vec::new(); contours.len()];
    for (i, k) in contours.iter().enumerate() {
        if let Some(ContourIdx(p)) = k.parent {
            children[p].push(i);
        }
    }
    let face = |i: usize| {
        let mut f = contours[i].path.clone();
        for &ch in &children[i] {
            f.extend(contours[ch].path.iter());
        }
        f
    };
    let spurious: Vec<bool> = (0..contours.len())
        .map(|i| contours[i].outer == drop_outer && deep_point(&face(i)).is_some_and(|p| covered(p, d * (1.0 - 1e-4) - 1e-6)))
        .collect();
    if !spurious.contains(&true) {
        return Ok(all_contours_to_path(&c, &arr.tidy.freed()));
    }
    let keep = (0..spurious.len()).filter(|&i| !has_marked_ancestor(&c, i, &spurious)).map(ContourIdx);
    Ok(contours_to_path(&c, keep, &arr.tidy.freed()))
}

/// Object → Path → Offset Path. Positive `delta` grows the filled area, negative insets it.
/// Closed subpaths are treated as a non-zero filled region; open subpaths are outlined with a
/// stroke of width `2|delta|` (butt caps). An open subpath whose last anchor sits on its first is
/// offset as a closed one.
///
/// If planar arrangement exceeds complexity or encounters a degenerate arrangement error,
/// gracefully preserves `path` unchanged to prevent rendering crashes or disappearing artwork (#4145).
/// Non-finite input returns an empty path.
pub fn offset_path(path: &PathData, delta: f64, join: Join, miter_limit: f64) -> PathData {
    try_offset_path(path, delta, join, miter_limit).unwrap_or_else(|e| match e {
        PathOpsError::NonFinite => PathData::default(),
        _ => path.clone(),
    })
}

/// An open subpath of three or more anchors whose last anchor lies within 1e-6 of its first (the
/// test Object → Path → Join applies to one path) as a closed subpath: the last anchor is merged
/// into the first, which takes its in-handle. Any other subpath is returned unchanged.
fn close_if_ends_meet(sp: &SubPath) -> SubPath {
    let mut sp = sp.clone();
    if !sp.closed
        && sp.anchors.len() > 2
        && sp.anchors.first().zip(sp.anchors.last()).is_some_and(|(f, l)| f.p.distance(l.p) < 1e-6)
        && let Some(last) = sp.anchors.pop()
        && let Some(first) = sp.anchors.first_mut()
    {
        first.h_in = last.h_in;
        sp.closed = true;
    }
    sp
}

fn has_marked_ancestor(c: &Contours, mut i: usize, marked: &[bool]) -> bool {
    loop {
        if marked[i] {
            return true;
        }
        match c[ContourIdx(i)].parent {
            Some(ContourIdx(p)) => i = p,
            None => return false,
        }
    }
}

/// A point well inside the face that the closed subpaths of `bp` bound under the even-odd rule: the
/// midpoint of its widest span on three horizontal lines.
fn deep_point(bp: &BezPath) -> Option<kurbo::Point> {
    use kurbo::Shape;
    let r = bp.bounding_box();
    if !(r.width() > 0.0 && r.height() > 0.0) {
        return None;
    }
    let lines = [0.5, 0.3, 0.7].map(|f| r.y0 + r.height() * f);
    let mut best: Option<(f64, kurbo::Point)> = None;
    for (y, xs) in lines.into_iter().zip(crossings(bp, lines)) {
        for w in xs.as_chunks::<2>().0 {
            let span = w[1] - w[0];
            if best.is_none_or(|(b, _)| span > b) {
                best = Some((span, kurbo::Point::new((w[0] + w[1]) / 2.0, y)));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Each segment of `bp` with its bounding box.
fn boxed_segments(bp: &BezPath) -> Vec<(kurbo::Rect, kurbo::PathSeg)> {
    use kurbo::ParamCurveExtrema;
    bp.segments().map(|s| (s.bounding_box(), s)).collect()
}

/// Whether a segment with bounding box `b` could lie within `r` of `p`: the box is inflated by `r`
/// and by slack for rounding in the box and in the curve evaluation, which grows with the coordinates.
fn box_may_reach(b: &kurbo::Rect, p: kurbo::Point, r: f64) -> bool {
    let reach = r + 1e-6 + 1e-9 * p.x.abs().max(p.y.abs());
    p.x >= b.x0 - reach && p.x <= b.x1 + reach && p.y >= b.y0 - reach && p.y <= b.y1 + reach
}

/// Most segments in a leaf of a [`SegmentTree`].
const TREE_LEAF: usize = 8;

/// A path's segments in a tree of bounding boxes, built once and searched for the segments near a point.
struct SegmentTree<S = kurbo::PathSeg> {
    /// The segments, ordered so that each leaf holds a run of them.
    segs: Vec<(kurbo::Rect, S)>,
    /// The nodes, each one followed by the nodes below it.
    nodes: Vec<TreeNode>,
}

struct TreeNode {
    /// The union of the boxes below this node. A box holding NaN never passes [`box_may_reach`],
    /// and the union leaves its NaN out.
    bounds: kurbo::Rect,
    /// The segments of a leaf; empty for a node with nodes below it.
    leaf: std::ops::Range<usize>,
    /// The first node after this one that is not below it.
    next: usize,
}

impl<S> SegmentTree<S> {
    fn new(mut segs: Vec<(kurbo::Rect, S)>) -> Self {
        let mut nodes = Vec::new();
        Self::split(&mut segs, 0, &mut nodes);
        Self { segs, nodes }
    }

    /// Adds the nodes for `segs`, which start at index `start` of the whole list: past
    /// [`TREE_LEAF`] segments, halves them along the wider side of their bounds.
    fn split(segs: &mut [(kurbo::Rect, S)], start: usize, nodes: &mut Vec<TreeNode>) {
        let empty = kurbo::Rect::new(f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        let bounds = segs.iter().fold(empty, |u, (b, _)| u.union(*b));
        let at = nodes.len();
        let leaf = if segs.len() <= TREE_LEAF { start..start + segs.len() } else { start..start };
        nodes.push(TreeNode { bounds, leaf, next: at + 1 });
        if segs.len() > TREE_LEAF {
            let wide = bounds.width() >= bounds.height();
            let center = |b: &kurbo::Rect| if wide { b.x0 + b.x1 } else { b.y0 + b.y1 };
            let mid = segs.len() / 2;
            segs.select_nth_unstable_by(mid, |a, b| center(&a.0).total_cmp(&center(&b.0)));
            let (low, high) = segs.split_at_mut(mid);
            Self::split(low, start, nodes);
            Self::split(high, start + mid, nodes);
            let end = nodes.len();
            if let Some(n) = nodes.get_mut(at) {
                n.next = end;
            }
        }
    }

    /// Whether `test` holds for a segment in a leaf whose bounds [`box_may_reach`] allows. Stops at
    /// the first segment it holds for.
    fn any_near(&self, p: kurbo::Point, r: f64, mut test: impl FnMut(&(kurbo::Rect, S)) -> bool) -> bool {
        let mut i = 0;
        while let Some(n) = self.nodes.get(i) {
            if !box_may_reach(&n.bounds, p, r) {
                i = n.next;
            } else if n.leaf.is_empty() {
                i += 1;
            } else if self.segs.get(n.leaf.clone()).is_some_and(|run| run.iter().any(&mut test)) {
                return true;
            } else {
                i = n.next;
            }
        }
        false
    }
}

/// Whether some segment lies closer than `r` to `p`. A segment whose box is too far away can't, so
/// it is skipped without the costly nearest-point search, and the search stops at the first
/// segment that does.
fn any_within(tree: &SegmentTree, p: kurbo::Point, r: f64) -> bool {
    use kurbo::ParamCurveNearest;
    r > 0.0 && tree.any_near(p, r, |(b, s)| box_may_reach(b, p, r) && s.nearest(p, 1e-6).distance_sq.sqrt() < r)
}

#[cfg(test)]
mod tests {
    use kurbo::Shape;

    use super::*;

    /// The check as it was: the nearest distance over every segment, then compared.
    fn dist_to(bp: &BezPath, p: kurbo::Point) -> f64 {
        use kurbo::ParamCurveNearest;
        bp.segments().map(|s| s.nearest(p, 1e-6).distance_sq).fold(f64::INFINITY, f64::min).sqrt()
    }

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
        /// A coordinate on a coarse grid, so segments touch, coincide and nest often.
        fn grid(&mut self, n: f64) -> f64 {
            (self.next() * n).floor()
        }
    }

    /// A filled bar whose only counter is a thin slit across its middle: the widest span of the
    /// outer boundary runs through the slit, within any small inset of the outline.
    fn slit_bar() -> PathData {
        let mut bp = BezPath::new();
        bp.move_to((0.0, 0.0));
        bp.line_to((100.0, 0.0));
        bp.line_to((100.0, 40.0));
        bp.line_to((0.0, 40.0));
        bp.close_path();
        bp.move_to((10.0, 19.5));
        bp.line_to((10.0, 20.5));
        bp.line_to((90.0, 20.5));
        bp.line_to((90.0, 19.5));
        bp.close_path();
        PathData::from_bezpath(&bp)
    }

    /// An inset keeps a shape whose counter runs through its middle (vectorcraft#12686: glyphs such
    /// as a "g" vanished under small negative offsets and came back under larger ones).
    #[test]
    fn inset_keeps_a_shape_with_a_counter_through_its_middle() {
        let bar = slit_bar();
        for d in [0.25, 0.5, 1.0, 2.0] {
            let inset = try_offset_path(&bar, -d, Join::Round, 4.0).unwrap().to_bezpath();
            let width = inset.bounding_box().width();
            assert!((width - (100.0 - 2.0 * d)).abs() < 0.01, "inset by {d} left a bar {width} wide");
            assert_eq!(inset.winding(kurbo::Point::new(50.0, 20.0)), 0, "inset by {d} filled the slit");
        }
    }

    /// Growing a frame keeps the gap around an island that runs through the middle of its hole: the
    /// widest span of the hole's outline runs through the island.
    #[test]
    fn growing_keeps_the_gap_around_an_island_through_its_middle() {
        let mut frame = kurbo::Rect::new(-20.0, -20.0, 120.0, 60.0).to_path(0.1);
        frame.extend(slit_bar().to_bezpath().reverse_subpaths());
        let frame = PathData::from_bezpath(&frame);
        for d in [0.25, 1.0, 2.0] {
            let grown = try_offset_path(&frame, d, Join::Miter, 4.0).unwrap().to_bezpath();
            assert_ne!(grown.winding(kurbo::Point::new(50.0, d / 2.0)), 0, "growing by {d} left the hole's edge in place");
            assert_eq!(grown.winding(kurbo::Point::new(50.0, 10.0)), 0, "growing by {d} filled the gap");
            assert_ne!(grown.winding(kurbo::Point::new(50.0, 20.0)), 0, "growing by {d} lost the island");
        }
    }

    /// A curved ring whose wall is thin beside the size of the ring stays under an inset, and loses
    /// `d` from each side of the wall.
    #[test]
    fn inset_keeps_a_thin_curved_ring() {
        // The counter's anchors sit between those of the outline, so a coarse flattening bends the
        // two curves differently.
        let circle = |r: f64, turn: f64| kurbo::Affine::rotate(turn) * kurbo::Circle::new((0.0, 0.0), r).to_path(1.0);
        for (size, wall) in [(10.0, 0.4), (100.0, 2.0), (1000.0, 8.0)] {
            let mut ring = circle(size, 0.1);
            ring.extend(circle(size - wall, 0.9).reverse_subpaths());
            let ring = PathData::from_bezpath(&ring);
            for part in [0.1, 0.25, 0.4] {
                let d = wall * part;
                let left = crate::area(&try_offset_path(&ring, -d, Join::Round, 4.0).unwrap(), FillRule::NonZero);
                let want = crate::area(&ring, FillRule::NonZero) * (1.0 - 2.0 * part);
                assert!((left - want).abs() < 0.1 * want, "ring of {size} with wall {wall} inset by {d}: {left}, not {want}");
            }
        }
    }

    #[test]
    fn nearby_segment_check_agrees_with_the_full_scan() {
        let mut rng = Lcg(7);
        let (mut hits, mut skipped) = (0, 0);
        for case in 0..400 {
            let n = [3.0, 6.0, 20.0][case % 3];
            let mut bp = BezPath::new();
            for _ in 0..1 + (rng.next() * 12.0) as usize {
                let pt = |rng: &mut Lcg| kurbo::Point::new(rng.grid(n), rng.grid(n));
                let a = pt(&mut rng);
                bp.move_to(a);
                match (rng.next() * 5.0) as u32 {
                    0 => bp.line_to(a), // zero length
                    1 => bp.line_to(pt(&mut rng)),
                    2 => bp.quad_to(pt(&mut rng), pt(&mut rng)),
                    3 => bp.curve_to(pt(&mut rng), pt(&mut rng), pt(&mut rng)),
                    _ => {
                        // A circle, touching or nested in others.
                        let r = 1.0 + rng.grid(n / 2.0);
                        bp.extend(kurbo::Circle::new(a, r).to_path(0.01));
                    }
                }
                if rng.next() < 0.3 {
                    bp.close_path();
                }
            }
            // The same geometry far from the origin too, where the rounding slack matters.
            let shift = [0.0, 1e6, 1e9][case % 3];
            let bp = kurbo::Affine::translate((shift, -shift)) * bp;
            let segs = boxed_segments(&bp);
            let tree = SegmentTree::new(segs.clone());
            for _ in 0..40 {
                // On the grid (on segments and their ends) and off it.
                let p = if rng.next() < 0.5 {
                    kurbo::Point::new(rng.grid(n), rng.grid(n))
                } else {
                    kurbo::Point::new(rng.next() * (n + 2.0) - 1.0, rng.next() * (n + 2.0) - 1.0)
                };
                let p = kurbo::Point::new(p.x + shift, p.y - shift);
                let nearest = dist_to(&bp, p);
                // Radii around the true distance (where a wrong skip would show), just outside a
                // segment's box, and the usual kind.
                let box_gap =
                    segs.iter().map(|(b, _)| (b.x0 - p.x).max(p.x - b.x1).max(b.y0 - p.y).max(p.y - b.y1).max(0.0)).fold(f64::INFINITY, f64::min);
                for r in [
                    nearest,
                    nearest * (1.0 - 1e-9),
                    nearest * (1.0 + 1e-9),
                    nearest + 1e-6,
                    box_gap + 5e-7,
                    box_gap + 2e-6,
                    0.0,
                    -1.0,
                    1e-7,
                    rng.next() * 3.0,
                    1e6,
                ] {
                    assert_eq!(any_within(&tree, p, r), nearest < r, "case {case} p {p:?} r {r} nearest {nearest}");
                    hits += usize::from(nearest < r);
                    // Every segment the box test skips is really out of reach.
                    for (b, s) in &segs {
                        if r > 0.0 && !box_may_reach(b, p, r) {
                            skipped += 1;
                            use kurbo::ParamCurveNearest;
                            assert!(s.nearest(p, 1e-6).distance_sq.sqrt() >= r, "case {case} skipped a segment within {r} of {p:?}");
                        }
                    }
                }
            }
        }
        assert!(hits > 1000 && skipped > 10_000, "{hits} {skipped}");
        assert!(!any_within(&SegmentTree::new(vec![]), kurbo::Point::ZERO, 1.0));
    }

    /// The test over every segment in path order, with no tree.
    fn any_within_by_scan(segs: &[(kurbo::Rect, kurbo::PathSeg)], p: kurbo::Point, r: f64) -> bool {
        use kurbo::ParamCurveNearest;
        r > 0.0 && segs.iter().any(|(b, s)| box_may_reach(b, p, r) && s.nearest(p, 1e-6).distance_sq.sqrt() < r)
    }

    /// A grid of `n` by `n` unit lines, 10 apart.
    fn line_grid(n: usize) -> Vec<(kurbo::Rect, kurbo::PathSeg)> {
        let mut bp = BezPath::new();
        for i in 0..n {
            for j in 0..n {
                let (x, y) = (i as f64 * 10.0, j as f64 * 10.0);
                bp.move_to((x, y));
                bp.line_to((x + 1.0, y));
            }
        }
        boxed_segments(&bp)
    }

    #[test]
    fn the_tree_tests_only_the_segments_near_the_point() {
        let tree = SegmentTree::new(line_grid(100));
        for (p, r) in [((500.5, 500.0), 0.25), ((503.0, 505.0), 2.0), ((-50.0, -50.0), 1.0)] {
            let p = kurbo::Point::new(p.0, p.1);
            let mut tested = 0;
            tree.any_near(p, r, |_| {
                tested += 1;
                false
            });
            assert!(tested <= 4 * TREE_LEAF, "{tested} of 10000 segments tested at {p:?} within {r}");
        }
        // A radius that takes in the whole grid tests every segment.
        let mut tested = 0;
        tree.any_near(kurbo::Point::new(500.0, 500.0), 1e6, |_| {
            tested += 1;
            false
        });
        assert_eq!(tested, 10_000);
    }

    #[test]
    fn the_tree_holds_every_segment_once_at_any_size() {
        for n in [0, 1, TREE_LEAF - 1, TREE_LEAF, TREE_LEAF + 1, 2 * TREE_LEAF + 1, 100, 1000] {
            let mut bp = BezPath::new();
            for i in 0..n {
                bp.move_to((i as f64, 0.0));
                bp.line_to((i as f64, 1.0));
            }
            let tree = SegmentTree::new(boxed_segments(&bp));
            let mut xs = vec![];
            tree.any_near(kurbo::Point::new(0.0, 0.0), 1e9, |(b, _)| {
                xs.push(b.x0);
                false
            });
            xs.sort_by(f64::total_cmp);
            assert_eq!(xs, (0..n).map(|i| i as f64).collect::<Vec<_>>());
        }
    }

    #[test]
    fn the_tree_answers_like_the_scan_when_boxes_are_not_finite() {
        // Boxes with NaN or infinite sides, as extreme coordinates can give, among ordinary ones.
        let line = |x: f64| kurbo::PathSeg::Line(kurbo::Line::new((x, 0.0), (x + 1.0, 0.0)));
        let mut segs: Vec<(kurbo::Rect, kurbo::PathSeg)> =
            (0..40).map(|i| (line(f64::from(i) * 5.0).bounding_box(), line(f64::from(i) * 5.0))).collect();
        for (k, b) in [
            kurbo::Rect::new(f64::NAN, 0.0, 1.0, 1.0),
            kurbo::Rect::new(0.0, f64::NAN, 1.0, 1.0),
            kurbo::Rect::new(0.0, 0.0, f64::NAN, 1.0),
            kurbo::Rect::new(0.0, 0.0, 1.0, f64::NAN),
            kurbo::Rect::new(f64::NEG_INFINITY, -1.0, f64::INFINITY, 1.0),
            kurbo::Rect::new(f64::NAN, f64::NAN, f64::NAN, f64::NAN),
        ]
        .into_iter()
        .enumerate()
        {
            segs.insert(k * 6, (b, line(1000.0 + k as f64 * 5.0)));
        }
        for every_box_is_nan in [false, true] {
            if every_box_is_nan {
                segs.iter_mut().for_each(|(b, _)| *b = kurbo::Rect::new(f64::NAN, f64::NAN, f64::NAN, f64::NAN));
            }
            let tree = SegmentTree::new(segs.clone());
            for x in [-3.0, 0.5, 7.0, 100.0, 1000.5, 1012.0, 1e6] {
                for r in [0.5, 2.0, 50.0, 1e7] {
                    let p = kurbo::Point::new(x, 0.25);
                    assert_eq!(any_within(&tree, p, r), any_within_by_scan(&segs, p, r), "{every_box_is_nan} {p:?} {r}");
                }
            }
        }
    }

    /// Paths across the kinds of input the offset treats differently.
    fn offset_inputs() -> Vec<PathData> {
        let mut rng = Lcg(31);
        let mut paths = vec![];
        let from = |bp: &BezPath| PathData::from_bezpath(bp);
        // Separate shapes with no overlaps.
        let mut islands = BezPath::new();
        for i in 0..5 {
            for j in 0..5 {
                let (x, y) = (f64::from(i) * 20.0, f64::from(j) * 20.0);
                islands.extend(kurbo::Rect::new(x, y, x + 12.0, y + 12.0).to_path(0.1));
            }
        }
        paths.push(from(&islands));
        // A compound path with holes, some of a radius equal to the offsets below.
        for small in [0.8, 1.0, 2.0] {
            let mut plate = kurbo::Rect::new(0.0, 0.0, 100.0, 100.0).to_path(0.1);
            for i in 0..4 {
                for j in 0..4 {
                    let r = if (i + j) % 2 == 0 { small } else { 4.0 };
                    plate.extend(kurbo::Circle::new((12.5 + 25.0 * f64::from(i), 12.5 + 25.0 * f64::from(j)), r).to_path(0.01).reverse_subpaths());
                }
            }
            paths.push(from(&plate));
        }
        // A self-crossing star, closed and open.
        let star = |close: bool| {
            let mut bp = BezPath::new();
            for i in 0..=7 {
                let t = f64::from(i) * 3.0 / 7.0 * std::f64::consts::TAU;
                let p = (50.0 + 40.0 * t.cos(), 50.0 + 40.0 * t.sin());
                if i == 0 { bp.move_to(p) } else { bp.line_to(p) }
            }
            if close {
                bp.close_path();
            }
            bp
        };
        paths.push(from(&star(true)));
        paths.push(from(&star(false)));
        // Short paths: one line, one curve, a single anchor, and a path whose ends meet.
        for svg in ["M0,0 L10,0", "M0,0 C5,10 10,-10 15,0", "M3,3", "M0,0 L10,0 L10,10 L0,0"] {
            paths.push(from(&BezPath::from_svg(svg).unwrap()));
        }
        // An open zigzag whose stroke leaves many small holes.
        let mut zigzag = BezPath::new();
        for row in 0..4 {
            for col in 0..40 {
                let c = if row % 2 == 0 { col } else { 39 - col };
                let p = (f64::from(c) * 1.6, f64::from(row) * 6.0 + if col % 2 == 0 { 0.0 } else { 2.0 });
                if row == 0 && col == 0 { zigzag.move_to(p) } else { zigzag.line_to(p) }
            }
        }
        paths.push(from(&zigzag));
        // Random curves that cross themselves and each other, near the origin and far from it.
        for case in 0..18 {
            let n = [6.0, 40.0][case % 2];
            let mut bp = BezPath::new();
            for _ in 0..1 + case % 4 {
                let pt = |rng: &mut Lcg| kurbo::Point::new(rng.grid(n), rng.grid(n));
                bp.move_to(pt(&mut rng));
                for _ in 0..2 + (rng.next() * 5.0) as usize {
                    match (rng.next() * 3.0) as u32 {
                        0 => bp.line_to(pt(&mut rng)),
                        1 => bp.quad_to(pt(&mut rng), pt(&mut rng)),
                        _ => bp.curve_to(pt(&mut rng), pt(&mut rng), pt(&mut rng)),
                    }
                }
                if rng.next() < 0.6 {
                    bp.close_path();
                }
            }
            let shift = [0.0, 0.0, 1e6][case % 3];
            paths.push(from(&(kurbo::Affine::translate((shift, -shift)) * bp)));
        }
        paths
    }

    #[test]
    fn offsets_with_the_tree_are_identical_to_offsets_with_the_scan() {
        let (mut checks, mut hits, mut misses) = (0, 0, 0);
        for path in offset_inputs() {
            for delta in [0.0, 0.05, 1.0, 5.0, 60.0, -0.05, -1.0, -5.0, -60.0] {
                for join in [Join::Round, Join::Miter, Join::Bevel] {
                    let found = std::cell::Cell::new((0, 0));
                    let by_scan = offset_with_check(&path, delta, join, 4.0, |part| {
                        let segs = boxed_segments(&part.to_bezpath());
                        let found = &found;
                        move |p, r| {
                            let v = any_within_by_scan(&segs, p, r);
                            found.set((found.get().0 + usize::from(v), found.get().1 + usize::from(!v)));
                            v
                        }
                    });
                    checks += 1;
                    hits += found.get().0;
                    misses += found.get().1;
                    assert_eq!(try_offset_path(&path, delta, join, 4.0), by_scan, "{path:?} by {delta} with {join:?}");
                }
            }
        }
        assert!(checks > 500 && hits > 200 && misses > 200, "{checks} {hits} {misses}");
    }

    #[test]
    fn growing_a_plate_with_many_holes_keeps_the_holes_that_stay() {
        // A plate with a grid of round holes: growing by 1 closes the narrow ones (radius <= 1)
        // and keeps the wide ones.
        let mut plate = BezPath::new();
        plate.extend(kurbo::Rect::new(0.0, 0.0, 200.0, 200.0).to_path(0.1));
        for i in 0..10 {
            for j in 0..10 {
                let r = if (i + j) % 2 == 0 { 0.8 } else { 4.0 };
                plate.extend(kurbo::Circle::new((10.0 + 20.0 * f64::from(i), 10.0 + 20.0 * f64::from(j)), r).to_path(0.01).reverse_subpaths());
            }
        }
        let out = offset_path(&PathData::from_bezpath(&plate), 1.0, Join::Round, 4.0);
        // The outer contour and the 50 wide holes; the 50 narrow ones are gone.
        assert_eq!(out.subpaths.len(), 1 + 50);
        // The holes left are the wide ones, shrunk to radius 3 and still centred on their grid point.
        let mut holes = 0;
        for sp in out.subpaths.iter().skip(1) {
            let b = PathData::single(sp.clone()).to_bezpath().bounding_box();
            let (cx, cy) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
            assert!((b.width() - 6.0).abs() < 0.05 && (b.height() - 6.0).abs() < 0.05, "{b:?}");
            let (i, j) = (((cx - 10.0) / 20.0).round(), ((cy - 10.0) / 20.0).round());
            assert!((cx - 10.0 - 20.0 * i).abs() < 0.05 && (cy - 10.0 - 20.0 * j).abs() < 0.05 && (i + j) % 2.0 != 0.0, "{b:?}");
            holes += 1;
        }
        assert_eq!(holes, 50);
    }

    #[test]
    fn dropping_a_spurious_offset_face_keeps_the_cut_sides_upright() {
        let plate = kurbo::Rect::new(0.17, 0.63, 70.91, 53.27);
        let mut fill = plate.to_path(0.1);
        fill.extend(kurbo::Circle::new((14.47, 12.83), 0.8).to_path(0.01).reverse_subpaths());
        // The round lobe cuts the left side of the grown plate in two places.
        fill.extend(kurbo::Circle::new((0.31, 24.38), 4.67).to_path(0.01));
        let path = PathData::from_bezpath(&fill);
        let d = 1.13;
        let ring = stroke_bez(&path.to_bezpath(), 2.0 * d, Cap::Butt, Join::Round, 4.0);
        let left = plate.x0 - d;
        let side = |s| match s {
            kurbo::PathSeg::Line(l) if (l.p0.x - left).abs() < 0.01 && (l.p1.x - left).abs() < 0.01 && (l.p1.y - l.p0.y).abs() > 1.0 => Some(l),
            _ => None,
        };
        let x = ring.segments().filter_map(side).find(|l| l.p0.x == l.p1.x).unwrap().p0.x;
        let unfiltered = offset_faces(vec![fill_bezpath(&path), ring, BezPath::new()], d, |_, _| false).unwrap();
        let grown = try_offset_path(&path, d, Join::Round, 4.0).unwrap();
        assert!(unfiltered.subpaths.len() > grown.subpaths.len(), "the offset must drop a face");

        let sides: Vec<_> = grown.to_bezpath().segments().filter_map(side).collect();
        assert!(sides.len() >= 2, "{sides:?}");
        assert!(sides.iter().all(|l| l.p0.x == x && l.p1.x == x), "{sides:?}");
    }

    #[test]
    fn stroke_region_unites_outlines_whatever_their_winding() {
        // A bar, and a square ring wound the other way that the bar runs into.
        let bar = kurbo::Rect::new(0.0, 0.0, 20.0, 4.0).to_path(0.1);
        let mut ring = kurbo::Rect::new(10.0, -8.0, 26.0, 12.0).to_path(0.1).reverse_subpaths();
        ring.extend(kurbo::Rect::new(14.0, -4.0, 22.0, 8.0).to_path(0.1).iter());
        let region = stroke_region(&[bar, ring]);
        let area = crate::area(&region, FillRule::NonZero);
        // Ring 16·20 − 8·12 = 224, plus the bar outside it (10·4) and inside its hole (6·4).
        assert!((area - (224.0 + 40.0 + 24.0)).abs() < 1e-6, "{area}");
    }

    /// 1,100 thin bars side by side, as the outline of one stroke. Swept together with the same bars
    /// lying across them, they cross more often than a sweep accepts.
    fn bars(across: bool) -> BezPath {
        let bar = |i: u32| {
            let at = f64::from(i) * 0.5;
            let upright = kurbo::Rect::new(at, 0.0, at + 0.25, 550.0);
            if across { kurbo::Rect::new(upright.y0, upright.x0, upright.y1, upright.x1) } else { upright }
        };
        (0..1100).flat_map(|i| bar(i).to_path(0.1)).collect()
    }

    #[test]
    fn a_stroke_region_reports_an_outline_it_cannot_sweep() {
        let square = kurbo::Rect::new(600.0, 0.0, 610.0, 10.0).to_path(0.1);
        let mut not_finite = kurbo::Rect::new(620.0, 0.0, 630.0, 10.0).to_path(0.1);
        not_finite.line_to((f64::NAN, 0.0));
        let mut crossed = bars(false);
        crossed.extend(bars(true));
        for (outline, error) in [(not_finite, PathOpsError::NonFinite), (crossed, PathOpsError::TooComplex)] {
            assert_eq!(try_stroke_region(std::slice::from_ref(&outline)), Err(error), "alone");
            assert!(stroke_region(std::slice::from_ref(&outline)).is_empty(), "{error:?}: alone");
            for outlines in [[square.clone(), outline.clone()], [outline, square.clone()]] {
                assert_eq!(try_stroke_region(&outlines), Err(error), "beside a square");
                let region = stroke_region(&outlines);
                let left = crate::area(&region, FillRule::NonZero);
                assert!((left - 100.0).abs() < 1e-6, "{error:?}: the square is left, not {left}");
                assert_eq!(region.to_bezpath().bounding_box(), square.bounding_box(), "{error:?}");
            }
        }
    }

    #[test]
    fn a_refused_outline_does_not_move_an_edge_of_the_stroke_region() {
        // The sweep levels the first edge at y = 0, nearer to the refused edge than to its own.
        let mut good = BezPath::new();
        good.move_to((0.0, 0.0));
        good.line_to((10.0, 9e-7));
        good.line_to((10.0, 4.0));
        good.line_to((0.0, 4.0));
        good.close_path();
        let mut refused = kurbo::Rect::new(-1.0, -4.0, 11.0, -3e-7).to_path(0.1);
        refused.move_to((20.0, 0.0));
        refused.line_to((f64::NAN, 0.0));
        refused.close_path();

        let alone = stroke_region(std::slice::from_ref(&good));
        assert!(!alone.is_empty());
        let outlines = [good, refused];
        assert_eq!(try_stroke_region(&outlines), Err(PathOpsError::NonFinite));
        assert_eq!(stroke_region(&outlines), alone);
    }

    #[test]
    fn a_stroke_region_reports_outlines_it_cannot_unite() {
        let outlines = [bars(false), bars(true)];
        for one in &outlines {
            assert!(try_stroke_region(std::slice::from_ref(one)).is_ok_and(|p| p.subpaths.len() == 1100));
        }
        assert_eq!(try_stroke_region(&outlines), Err(PathOpsError::TooComplex));
        assert!(stroke_region(&outlines).is_empty());
    }

    #[test]
    fn a_stroke_region_closes_a_subpath_drawn_on_after_a_close() {
        // A square, and from its first corner an open triangle on the other side of that corner.
        let mut outline = kurbo::Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1);
        outline.line_to((-10.0, 0.0));
        outline.line_to((0.0, -10.0));
        let region = try_stroke_region(&[outline]).unwrap();
        let area = crate::area(&region, FillRule::NonZero);
        assert!((area - 150.0).abs() < 1e-6, "{area}");
    }

    #[test]
    fn every_kind_of_segment_after_a_close_is_closed_at_the_next_move() {
        let (a, b, c) = (kurbo::Point::new(-10.0, 0.0), kurbo::Point::new(-10.0, -10.0), kurbo::Point::new(0.0, -10.0));
        for drawn in [PathEl::LineTo(b), PathEl::QuadTo(a, b), PathEl::CurveTo(a, b, c)] {
            let mut open = kurbo::Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1);
            open.push(drawn);
            let mut closed = open.clone();
            closed.close_path();
            let next = kurbo::Rect::new(30.0, 0.0, 40.0, 10.0).to_path(0.1);
            open.extend(next.iter());
            closed.extend(next.iter());
            assert_eq!(close_all(&open), closed, "{drawn:?}");
        }
    }

    #[test]
    fn a_stroke_region_takes_an_outline_without_its_first_move() {
        let square = kurbo::Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1);
        let (mut closed_first, mut drawn_first, mut nothing) = (BezPath::new(), BezPath::new(), BezPath::new());
        closed_first.extend(std::iter::once(PathEl::ClosePath).chain(square.iter()));
        drawn_first.extend([(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)].map(|p| PathEl::LineTo(p.into())));
        nothing.extend([PathEl::ClosePath]);
        for outline in [closed_first, drawn_first] {
            let area = crate::area(&try_stroke_region(std::slice::from_ref(&outline)).unwrap(), FillRule::NonZero);
            assert!((area - 100.0).abs() < 1e-6, "{outline:?}: {area}");
        }
        assert_eq!(try_stroke_region(&[nothing]), Ok(PathData::default()));

        let start = kurbo::Point::ORIGIN;
        let curve = PathEl::CurveTo((20.0, 0.0).into(), (0.0, 20.0).into(), start);
        let mut curve_first = BezPath::new();
        curve_first.extend([curve]);
        let mut with_move = BezPath::new();
        with_move.extend([PathEl::MoveTo(start), curve]);
        let swept_area = |outline| crate::area(&try_stroke_region(&[outline]).unwrap(), FillRule::NonZero);
        let expected = swept_area(with_move);
        let actual = swept_area(curve_first);
        assert!(expected > 0.0 && (actual - expected).abs() < 1e-6, "{actual} vs {expected}");

        let mut not_finite = BezPath::new();
        not_finite.extend([PathEl::CurveTo((f64::NAN, 0.0).into(), (0.0, 20.0).into(), start)]);
        assert_eq!(try_stroke_region(&[not_finite]), Err(PathOpsError::NonFinite));
    }

    #[test]
    fn a_stroke_region_reports_the_first_error_and_reports_it_from_a_turned_sweep() {
        let too_far = kurbo::Rect::new(1e14, 0.0, 1.1e14, 10.0).to_path(0.1);
        let mut not_finite = BezPath::new();
        not_finite.move_to((0.0, 0.0));
        not_finite.line_to((f64::INFINITY, 0.0));
        assert_eq!(try_stroke_region(&[too_far.clone(), not_finite.clone()]), Err(PathOpsError::Degenerate));
        assert_eq!(try_stroke_region(&[not_finite, too_far.clone()]), Err(PathOpsError::NonFinite));
        let turns = || crate::sweep_axis::TURNS.with(std::cell::Cell::get);
        let before = turns();
        assert_eq!(try_stroke_region(&[bars(false), too_far]), Err(PathOpsError::Degenerate));
        assert_eq!(turns(), before + 1, "a row of upright bars is swept turned");
    }

    #[test]
    fn outlines_without_an_area_give_an_empty_stroke_region() {
        let square = kurbo::Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1);
        let mut point = BezPath::new();
        point.move_to((3.0, 3.0));
        let mut line = point.clone();
        line.line_to((30.0, 3.0));
        assert_eq!(try_stroke_region(&[]), Ok(PathData::default()));
        for flat in [BezPath::new(), point, line] {
            assert_eq!(try_stroke_region(std::slice::from_ref(&flat)), Ok(PathData::default()), "{flat:?}");
            assert_eq!(try_stroke_region(&[flat.clone(), flat.clone()]), Ok(PathData::default()), "{flat:?}");
            let both = try_stroke_region(&[flat.clone(), square.clone()]).unwrap();
            assert!((crate::area(&both, FillRule::NonZero) - 100.0).abs() < 1e-6, "{flat:?}: {both:?}");
        }
    }

    #[test]
    fn miter_offset_finishes_where_the_sweep_used_to_loop() {
        // Issue #1028: with linesweeper 0.4 the sweep over this miter offset never finished and
        // its memory grew without bound, freezing the app. A synthetic outline (found by search)
        // with the same failure as the reported glyph; the exact coordinates matter.
        const OUTLINE: &str = "M74.359137297823,82.83738194552835 L88.097432485874,103.04979803227248 \
            L67.06936731196308,105.95779886823588 L53.29382873396223,98.53943925153727 \
            L29.684713319694094,94.17996020306241 L41.65480824807079,75.639672165115 \
            Q47.491034578751446,52.12555333014565 46.157302824282816,55.67193079127421 \
            Q69.08365151786553,53.9608681393331 68.37499772324333,51.17242466680129 \
            Q74.4136309339628,75.13284223919301 71.3309887459222,73.69128869058812 Z";
        let path = PathData::from_bezpath(&BezPath::from_svg(OUTLINE).unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        let input = path.clone();
        std::thread::spawn(move || tx.send(offset_path(&input, 1.8350459854022054, Join::Miter, 4.0)));
        let Ok(out) = rx.recv_timeout(std::time::Duration::from_secs(30)) else {
            // the stuck sweep keeps allocating on its thread: end the test binary now
            eprintln!("Offset Path didn't finish in 30 s (issue #1028)");
            std::process::exit(101);
        };
        let (before, after) = (crate::area(&path, FillRule::NonZero), crate::area(&out, FillRule::NonZero));
        assert_eq!(out.subpaths.len(), 1);
        assert!(after > before, "{before} → {after}");
    }

    fn outline_max_deviation(a: &BezPath, b: &BezPath) -> f64 {
        use craft_geom::Point;
        use kurbo::ParamCurve;
        let pa = PathData::from_bezpath(a);
        let pb = PathData::from_bezpath(b);
        let mut worst: f64 = 0.0;
        for (src, dst) in [(a, &pb), (b, &pa)] {
            for seg in src.segments() {
                for i in 0..=12 {
                    let p = seg.eval(i as f64 / 12.0);
                    let pt = Point::new(p.x, p.y);
                    worst = worst.max(dst.nearest(pt).unwrap().4);
                }
            }
        }
        worst
    }

    #[test]
    fn compact_stroke_spine_drops_colinear_points_without_moving_curved_outlines() {
        let width = 10.0;
        let cap = Cap::Round;
        let join = Join::Round;
        let miter = 4.0;
        // Dense colinear spine: compact outline should match the uncompacted one closely.
        let dense: Vec<craft_geom::Point> = (0..=40).map(|i| craft_geom::Point::new(i as f64 * 2.5, 50.0)).collect();
        let dense_path = PathData::single(SubPath::polyline(&dense, false));
        let dense_bez = dense_path.to_bezpath();
        assert_eq!(compact_stroke_spine(&dense_bez).elements().len(), 2);
        let compact = stroke_bez(&dense_bez, width, cap, join, miter);
        let raw = stroke_bez_without_spine_compact(&dense_bez, width, cap, join, miter);
        assert!(outline_max_deviation(&compact, &raw) <= 1e-3, "colinear compaction must not refit the stroke outline");
        let sparse = PathData::single(SubPath::polyline(&[craft_geom::Point::new(0.0, 50.0), craft_geom::Point::new(100.0, 50.0)], false));
        let sparse_outline = outline_stroke(&sparse, width, cap, join, miter);
        let compact_region = stroke_region(&[compact]);
        assert!(
            outline_max_deviation(&compact_region.to_bezpath(), &sparse_outline.to_bezpath()) <= 1e-3,
            "compacted colinear spine should outline like the endpoints alone"
        );
        // Sampled arc: only redundant vertices are removed; outline must track the raw stroke.
        let arc: Vec<craft_geom::Point> = (0..=32)
            .map(|i| {
                let t = i as f64 / 32.0 * std::f64::consts::PI;
                craft_geom::Point::new(50.0 + 50.0 * t.cos(), 50.0 + 8.0 * t.sin())
            })
            .collect();
        let arc_bez = PathData::single(SubPath::polyline(&arc, false)).to_bezpath();
        let arc_compact = stroke_bez(&arc_bez, width, cap, join, miter);
        let arc_raw = stroke_bez_without_spine_compact(&arc_bez, width, cap, join, miter);
        assert!(outline_max_deviation(&arc_compact, &arc_raw) <= 1e-3, "curved spine compaction must not refit the stroke outline");
    }

    #[test]
    fn stroke_compaction_preserves_shallow_bends_at_caps() {
        let spine = PathData::single(SubPath::polyline(
            &[craft_geom::Point::new(0.0, 0.0), craft_geom::Point::new(1.0, 0.0008), craft_geom::Point::new(12.0, 0.0)],
            false,
        ))
        .to_bezpath();
        let compact = stroke_bez(&spine, 12.0, Cap::Square, Join::Miter, 4.0);
        let raw = stroke_bez_without_spine_compact(&spine, 12.0, Cap::Square, Join::Miter, 4.0);
        assert!(outline_max_deviation(&compact, &raw) <= STROKE_TOL);
    }

    /// Horizontal closed bars cross vertical open lines only after their two offsets are united.
    fn crossing_offset_bars(count: u32) -> (PathData, PathData) {
        let span = f64::from(count) * 10.0 + 20.0;
        let mut closed = BezPath::new();
        let mut open = BezPath::new();
        for i in 0..count {
            let at = f64::from(i) * 10.0 + 10.0;
            closed.extend(kurbo::Rect::new(0.0, at, span, at + 6.0).to_path(0.1).iter());
            open.move_to((at, 0.0));
            open.line_to((at, span));
        }
        (PathData::from_bezpath(&closed), PathData::from_bezpath(&open))
    }

    #[test]
    fn mixed_negative_offset_bounds_its_final_union() {
        let (closed, open) = crossing_offset_bars(365);
        let inset = try_offset_path(&closed, -1.0, Join::Miter, 4.0).unwrap();
        let outline = try_offset_path(&open, 1.0, Join::Miter, 4.0).unwrap();
        assert!(!inset.is_empty() && !outline.is_empty());
        let (inset_bez, outline_bez) = (inset.to_bezpath(), outline.to_bezpath());
        // The pair limit is crossed only when the two otherwise valid results are united.
        assert!(crate::budget::sweep_fits_within([&inset_bez], MAX_OFFSET_SEGMENT_PAIRS));
        assert!(crate::budget::sweep_fits_within([&outline_bez], MAX_OFFSET_SEGMENT_PAIRS));
        assert!(!crate::budget::sweep_fits_within([&inset_bez, &outline_bez], MAX_OFFSET_SEGMENT_PAIRS));
        assert!(crate::budget::sweep_fits([&inset_bez, &outline_bez]));

        let mixed = PathData::new(closed.subpaths.into_iter().chain(open.subpaths).collect());
        assert!(matches!(try_offset_path(&mixed, -1.0, Join::Miter, 4.0), Err(PathOpsError::TooComplex)), "mixed union must refuse excessive work");
        assert_eq!(offset_path(&mixed, -1.0, Join::Miter, 4.0), mixed);
    }

    #[test]
    fn mixed_negative_offset_within_budget_still_unites_the_two_regions() {
        let (closed, open) = crossing_offset_bars(3);
        let inset = try_offset_path(&closed, -1.0, Join::Miter, 4.0).unwrap();
        let outline = try_offset_path(&open, 1.0, Join::Miter, 4.0).unwrap();
        let expected = crate::boolean::try_unite_all(&[(&inset, FillRule::NonZero), (&outline, FillRule::NonZero)]).unwrap();
        assert!(!expected.is_empty());
        let mixed = PathData::new(closed.subpaths.into_iter().chain(open.subpaths).collect());
        assert_eq!(try_offset_path(&mixed, -1.0, Join::Miter, 4.0).unwrap(), expected);
    }

    #[test]
    fn offset_path_recovers_gracefully_when_complexity_exceeds_budget() {
        // Issue #4145: dense overlapping geometry must not hang or panic; if complexity passes
        // the offset cap, try_offset_path reports PathOpsError::TooComplex and offset_path
        // preserves the input path unchanged.
        let mut bp = BezPath::new();
        for i in 0..300 {
            let offset = i as f64 * 0.1;
            let rect = kurbo::Rect::new(offset, offset, offset + 100.0, offset + 100.0);
            bp.extend(rect.to_path(0.1).iter());
        }
        let path = PathData::from_bezpath(&bp);
        assert_eq!(try_offset_path(&path, 5.0, Join::Round, 4.0), Err(PathOpsError::TooComplex));
        let res = offset_path(&path, 5.0, Join::Round, 4.0);
        assert_eq!(res, path);
    }

    /// A sweep whose windings contradict each other gives an error and not an empty offset, and
    /// [`offset_path`] keeps the path then.
    #[test]
    fn contradicting_windings_do_not_empty_an_offset() {
        use crate::boolean::with_failing_passes;
        let path = PathData::from_bezpath(&kurbo::Rect::new(0.0, 0.0, 100.0, 100.0).to_path(0.1));
        for delta in [5.0, -5.0] {
            assert_eq!(with_failing_passes(0..1, || try_offset_path(&path, delta, Join::Miter, 4.0)), Err(PathOpsError::Degenerate), "{delta}");
            assert_eq!(with_failing_passes(0..1, || offset_path(&path, delta, Join::Miter, 4.0)), path, "{delta}");
        }
    }

    #[test]
    fn outline_stroke_distinguishes_non_finite_and_nonpositive_widths() {
        let mut bp = BezPath::new();
        bp.move_to((0.0, 0.0));
        bp.line_to((10.0, 0.0));
        bp.line_to((10.0, 10.0));
        let path = PathData::from_bezpath(&bp);
        let outline = |width| outline_stroke_or_refusal(&path, width, Cap::Butt, Join::Round, 4.0);
        for width in [f64::NAN, f64::INFINITY] {
            assert_eq!(outline(width), Err(PathOpsError::NonFinite));
        }
        for width in [0.0, -1.0] {
            assert!(outline(width).unwrap().is_empty());
        }
    }

    #[test]
    fn offset_path_returns_empty_on_non_finite() {
        let rect = kurbo::Rect::new(0.0, 0.0, 100.0, 100.0);
        let path = PathData::from_bezpath(&rect.to_path(0.1));
        assert_eq!(try_offset_path(&path, f64::NAN, Join::Round, 4.0), Err(PathOpsError::NonFinite));
        assert_eq!(try_offset_path(&path, f64::INFINITY, Join::Round, 4.0), Err(PathOpsError::NonFinite));
        assert!(offset_path(&path, f64::NAN, Join::Round, 4.0).is_empty());
        assert!(offset_path(&path, f64::INFINITY, Join::Round, 4.0).is_empty());

        // Even with dense overlapping geometry, non-finite points return NonFinite error and empty rather than fallback.
        let mut bp = BezPath::new();
        for i in 0..300 {
            let offset = i as f64 * 0.1;
            let rect = kurbo::Rect::new(offset, offset, offset + 100.0, offset + 100.0);
            bp.extend(rect.to_path(0.1).iter());
        }
        let mut dense_non_finite = PathData::from_bezpath(&bp);
        dense_non_finite.subpaths.push(SubPath::polyline(&[craft_geom::Point::new(f64::NAN, 0.0), craft_geom::Point::new(10.0, 10.0)], true));
        assert_eq!(try_offset_path(&dense_non_finite, 5.0, Join::Round, 4.0), Err(PathOpsError::NonFinite));
        assert!(offset_path(&dense_non_finite, 5.0, Join::Round, 4.0).is_empty());
    }

    #[test]
    fn inset_handles_on_end_points_stays_finite() {
        let mut bp = BezPath::new();
        bp.move_to((0.0, 0.0));
        bp.line_to((600.0, 0.0));
        bp.line_to((600.0, 500.0));
        bp.curve_to((600.0, 500.0), (570.0, 712.0), (300.0, 750.0));
        bp.curve_to((30.0, 712.0), (0.0, 500.0), (0.0, 500.0));
        bp.close_path();
        let shield = PathData::from_bezpath(&bp);

        for d in [37.16, 63.83, 71.37, 71.47, 71.5, 72.78, 74.85, 113.87, 113.89, 114.06, 114.12, 118.58, 118.59, 118.76] {
            let inset = try_offset_path(&shield, -d, Join::Miter, 4.0);
            assert!(inset.as_ref().is_ok_and(|p| !p.is_empty()), "inset {d}: {inset:?}");
        }
    }

    #[test]
    fn a_nudged_handle_keeps_its_own_direction() {
        let anchor = kurbo::Point::new(1000.0, 1000.0);
        let handle = kurbo::Point::new(1000.0, 1000.000005);
        let toward = [kurbo::Point::new(1100.0, 1000.0), kurbo::Point::new(1100.0, 1100.0)];
        let moved = off_anchor(anchor, handle, toward, 1e-5);
        assert!(moved.x == anchor.x && moved.y > handle.y, "{moved:?}");
    }
}
