//! Pathfinder operations on a stack whose shapes pass over and under each other.

use std::collections::HashMap;
use std::ops::Range;

use craft_geom::{FillRule, PathData, Rect};
use kurbo::{BezPath, ParamCurve, ParamCurveExtrema, PathSeg, Point};

use super::{
    Found, PathfinderOp, Region, Shape, Sides, arrangement_of, arrangement_within, contour_trees, coverages, divide_outcome, each_classified_face,
    each_classified_group, found_faces, keyed, one, outlines, pathfinder_checked, regions_found, renumber,
};
use crate::PathOpsError;
use crate::boolean::{Arrangement, DEFAULT_PRECISION, contours_to_path, eps_for, fill_bezpath};

/// A run of a Pathfinder stack whose parts pass over and under each other. Outside the areas of
/// `raised`, the parts lie in their order in the stack. Shapes of the stack before and after the run
/// stay below and above it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Weave {
    /// The shapes of each part: ranges of the stack, back to front, that do not overlap.
    pub parts: Vec<Range<usize>>,
    /// The areas in which a part is raised, back to front: there, the part lies above the parts
    /// that are not raised and those of earlier areas.
    pub raised: Vec<Raised>,
}

/// An area in which a part of a [`Weave`] is raised.
#[derive(Clone, Debug, PartialEq)]
pub struct Raised {
    /// The index of the part in [`Weave::parts`].
    pub part: usize,
    pub area: PathData,
    pub rule: FillRule,
}

/// Where [`regions_woven`] splits an area that the same shapes cover.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WovenSplit {
    /// Where another shape is in front.
    Front,
    /// Where the shapes lie in another order.
    Order,
}

/// A stack of `shapes` shapes with the areas that its weaves raise parts in. The areas follow the
/// shapes as inputs of an arrangement.
struct Woven<'a> {
    shapes: usize,
    weaves: &'a [Weave],
    /// The weave and area indices of sweepable areas that overlap their parts' bounds, in order.
    areas: Vec<(usize, usize)>,
}

impl<'a> Woven<'a> {
    /// `None` when no part is raised in an area.
    fn new(shapes: &[Shape], weaves: &'a [Weave]) -> Option<Self> {
        let finite = |a: &PathData| a.subpaths.iter().flat_map(|sp| &sp.anchors).all(|a| [a.p, a.h_in, a.h_out].iter().all(|p| p.is_finite()));
        let mut areas = vec![];
        for (i, w) in weaves.iter().enumerate().filter(|(_, w)| w.parts.len() > 1 && !w.raised.is_empty()) {
            let bounds: Vec<_> = w
                .parts
                .iter()
                .map(|p| shapes.get(p.start..p.end.min(shapes.len()))?.iter().filter_map(|s| s.path.control_bounds()).reduce(|a, b| a.union(b)))
                .collect();
            for (k, r) in w.raised.iter().enumerate() {
                if let Some(&Some(b)) = bounds.get(r.part)
                    && !r.area.is_empty()
                    && finite(&r.area)
                    && r.area.control_bounds().is_some_and(|a| overlap(a, b))
                {
                    areas.push((i, k));
                }
            }
        }
        (!areas.is_empty()).then_some(Self { shapes: shapes.len(), weaves, areas })
    }

    fn raised(&self, area: usize) -> Option<&'a Raised> {
        let (w, k) = *self.areas.get(area)?;
        self.weaves.get(w)?.raised.get(k)
    }

    /// The arrangement of `shapes`, which are this stack's, and the areas.
    fn arrangement(&self, shapes: &[Shape], precision: f64) -> Option<Arrangement> {
        arrangement_of(self.with_areas(outlines(shapes), 0..self.areas.len()), precision).ok()
    }

    /// `outlines`, which are closed, and `areas` after them. The areas are cut off where they would
    /// widen the sweep's tolerance, which grows with the farthest coordinate.
    fn with_areas(&self, mut outlines: Vec<(BezPath, FillRule)>, areas: impl Iterator<Item = usize>) -> Vec<(BezPath, FillRule)> {
        let limit = outlines.iter().map(|(p, _)| reach(p)).fold(AREA_REACH, f64::max);
        let handles = limit.max(TOLERANCE_REACH);
        outlines.extend(areas.filter_map(|a| self.raised(a)).map(|r| (held_within(&r.area, limit, handles), r.rule)));
        outlines
    }

    /// The shapes of `cover` back to front as they lie where it covers. `cover` lists the inputs
    /// that cover a face, ascending: shapes, then areas.
    fn order(&self, cover: &[usize]) -> Vec<usize> {
        let (shapes, areas) = cover.split_at(cover.partition_point(|&i| i < self.shapes));
        let mut order = shapes.to_vec();
        // The areas are in the order of their weaves.
        let mut areas = areas.iter().filter_map(|i| self.areas.get(i - self.shapes)).peekable();
        while let Some(&&(weave, _)) = areas.peek() {
            let Some(w) = self.weaves.get(weave) else { break };
            // The place of each raised part above the others: that of the last area around the face.
            let mut places: HashMap<usize, usize> = HashMap::new();
            while let Some(&(_, k)) = areas.next_if(|(i, _)| *i == weave) {
                if let Some(r) = w.raised.get(k) {
                    places.insert(r.part, k + 1);
                }
            }
            let part = |i: usize| {
                let p = w.parts.partition_point(|r| r.end <= i);
                w.parts.get(p).is_some_and(|r| r.contains(&i)).then_some(p)
            };
            // The weaves inside this one have only moved shapes within one of its parts.
            let (Some(first), Some(last)) = (order.iter().position(|&i| part(i).is_some()), order.iter().rposition(|&i| part(i).is_some())) else {
                continue;
            };
            if let Some(run) = order.get_mut(first..=last) {
                run.sort_by_key(|&i| part(i).and_then(|p| places.get(&p)).copied().unwrap_or(0));
            }
        }
        order
    }
}

/// The class of the face on each side of every edge of `arr`, which `class` gives for the inputs that
/// cover it.
fn classes(arr: &Arrangement, class: impl FnMut(&Vec<usize>) -> Option<usize>) -> Sides {
    let (covers, mut sides) = coverages(arr);
    let classes: Vec<Option<usize>> = covers.iter().map(class).collect();
    renumber(arr, &mut sides, &classes);
    sides
}

fn positive(precision: f64) -> f64 {
    if precision.is_finite() && precision > 0.0 { precision } else { DEFAULT_PRECISION }
}

/// [`pathfinder_with`](super::pathfinder_with) on a stack whose shapes pass over and under each
/// other as `weaves` say. A weave inside a part of another one comes before it, and so does one that
/// raises parts of the same shapes below what the other one raises. Divide, Trim, Merge,
/// Crop, Hard Mix and Soft Mix take the shape that is in front in each place, and split a shape only
/// where what is in front changes (Soft Mix gives the same faces; [`regions_woven`] splits them by
/// the order of the shapes that it mixes). Crop crops to the last shape of the stack, wherever that
/// is raised. The other operations take each shape as a whole in its place in the stack, and so do
/// all of them, except Divide with an open path, when the shapes and areas together are more than one
/// sweep takes.
///
/// Divide with an open path divides as without weaves, then splits each piece by the areas that reach
/// over it, in a sweep for each piece. It divides as without weaves when one of these sweeps is too
/// large, when [`try_pathfinder_with`](super::try_pathfinder_with) reports
/// [`TooManyPieces`](crate::TooManyPieces), when the sweeps together make more than
/// [`SHAPE_BUILDER_MAX_MAP_EDGES`](crate::SHAPE_BUILDER_MAX_MAP_EDGES) edges, or with more than
/// [`SHAPE_BUILDER_MAX_SEGMENTS`](crate::SHAPE_BUILDER_MAX_SEGMENTS) segments of pieces and areas to go
/// through. A sixteenth of the number of areas counts as segments for each piece that several shapes
/// cover.
pub fn pathfinder_woven(op: PathfinderOp, shapes: &[Shape], weaves: &[Weave], precision: f64) -> Vec<Shape> {
    let precision = positive(precision);
    raised_result(op, shapes, weaves, precision).map_or_else(|| super::pathfinder_with(op, shapes, precision), |(pieces, _)| pieces)
}

/// [`pathfinder_woven`], or why the shapes cannot be combined without the areas. Unite fails when one
/// of the shapes is refused, which [`pathfinder_woven`] leaves out of the union. An operation also fails
/// with [`PathOpsError::Degenerate`] when the sweep cannot tell the outlines of one of the results;
/// [`pathfinder_woven`] gives the others then.
/// Divide with open paths always returns map errors [`PathOpsError::NonFinite`] and
/// [`PathOpsError::Degenerate`]. For a [`PathOpsError::TooComplex`] map error, it returns the
/// pieces from dividing the filled areas without the open paths, [`PathOpsError::Degenerate`]
/// if a contour pass left a piece out, or [`PathOpsError::TooComplex`] if there are no pieces.
pub fn try_pathfinder_woven(op: PathfinderOp, shapes: &[Shape], weaves: &[Weave], precision: f64) -> Result<Vec<Shape>, PathOpsError> {
    let precision = positive(precision);
    let (pieces, outcome) = raised_result(op, shapes, weaves, precision).unwrap_or_else(|| pathfinder_checked(op, shapes, precision));
    found_faces(pieces, outcome)
}

/// The result with raised areas and its outcome, which for Divide with open paths is that of the map it
/// cuts them with, or `None` to use the plain operation.
fn raised_result(op: PathfinderOp, shapes: &[Shape], weaves: &[Weave], precision: f64) -> Option<Found<Shape>> {
    let by_front = matches!(
        op,
        PathfinderOp::Divide | PathfinderOp::Trim | PathfinderOp::Merge | PathfinderOp::Crop | PathfinderOp::HardMix | PathfinderOp::SoftMix
    );
    if !by_front {
        return None;
    }
    let woven = Woven::new(shapes, weaves)?;
    if op == PathfinderOp::Divide && crate::has_open_path(shapes) {
        return Some(divide_with_open_paths(&woven, shapes, precision));
    }
    let arr = woven.arrangement(shapes, precision)?;
    Some(match op {
        PathfinderOp::Merge => merge(&woven, &arr, shapes),
        PathfinderOp::Trim => visible_parts(&arr, shapes, |cover| woven.order(cover).last().copied()),
        PathfinderOp::Crop => {
            let front = shapes.len().checked_sub(1)?;
            visible_parts(&arr, shapes, |cover| {
                let order = woven.order(cover);
                if order.contains(&front) { order.into_iter().rev().find(|&i| i != front) } else { None }
            })
        }
        _ => {
            let (regions, outcome) = regions_of(&woven, &arr, WovenSplit::Front);
            (keyed(regions, shapes), outcome)
        }
    })
}

/// [`regions_with`](super::regions_with) of a stack whose shapes pass over and under each other as `weaves` say
/// ([`pathfinder_woven`]). An area that the same shapes cover is split as `split` says.
/// [`Region::sources`] has the shape in front last: the others are ascending with
/// [`WovenSplit::Front`], and back to front with [`WovenSplit::Order`]. When the shapes and areas
/// together are more than one sweep takes, the shapes keep their order in the stack.
///
/// [`merge_regions`](super::merge_regions) unites such faces. [`FaceMerger`](super::FaceMerger) does
/// not know the edges that raised areas make, and takes a face for all of the area that its shapes
/// cover.
pub fn regions_woven(shapes: &[Shape], weaves: &[Weave], precision: f64, split: WovenSplit) -> Vec<Region> {
    found_regions(shapes, weaves, precision, split).0
}

/// [`regions_woven`], or why the sweep refuses the shapes without the areas. It also fails with
/// [`PathOpsError::Degenerate`] when the sweep cannot tell the outlines of one of the faces;
/// [`regions_woven`] gives the others then.
pub fn try_regions_woven(shapes: &[Shape], weaves: &[Weave], precision: f64, split: WovenSplit) -> Result<Vec<Region>, PathOpsError> {
    let (regions, outcome) = found_regions(shapes, weaves, precision, split);
    outcome.map(|()| regions)
}

/// [`regions_woven`] and why faces are missing.
fn found_regions(shapes: &[Shape], weaves: &[Weave], precision: f64, split: WovenSplit) -> Found<Region> {
    let precision = positive(precision);
    if let Some(woven) = Woven::new(shapes, weaves)
        && let Some(arr) = woven.arrangement(shapes, precision)
    {
        return regions_of(&woven, &arr, split);
    }
    match arrangement_of(outlines(shapes), precision) {
        Ok(arr) => regions_found(&arr),
        Err(e) => (vec![], Err(e)),
    }
}

/// The faces of `arr`, those of one set of shapes (and of one front or order of them) in turn.
fn regions_of(woven: &Woven, arr: &Arrangement, split: WovenSplit) -> Found<Region> {
    let mut sources: Vec<Vec<usize>> = vec![];
    let mut index: HashMap<Vec<usize>, usize> = HashMap::new();
    let classes = classes(arr, |cover| {
        let mut order = woven.order(cover);
        let front = order.pop()?;
        if split == WovenSplit::Front {
            order.sort_unstable();
        }
        order.push(front);
        Some(*index.entry(order).or_insert_with_key(|order| {
            sources.push(order.clone());
            sources.len() - 1
        }))
    });
    let mut faces: Vec<Vec<PathData>> = vec![vec![]; sources.len()];
    let outcome = each_classified_face(arr, sources.len(), &classes, |i, c, group| {
        let path = contours_to_path(c, group.iter().copied(), &arr.tidy);
        if let Some(f) = faces.get_mut(i).filter(|_| !path.is_empty()) {
            f.push(path);
        }
    });
    let regions = sources.into_iter().zip(faces).flat_map(|(sources, f)| f.into_iter().map(move |path| Region { path, sources: sources.clone() }));
    (regions.collect(), outcome)
}

/// For each of `shapes` that `front` gives for a face of `arr`, found by the inputs that cover it, one
/// shape of its faces.
fn visible_parts(arr: &Arrangement, shapes: &[Shape], front: impl Fn(&[usize]) -> Option<usize>) -> Found<Shape> {
    let classes = classes(arr, |cover| front(cover));
    let mut subpaths = vec![vec![]; shapes.len()];
    let outcome = each_classified_face(arr, shapes.len(), &classes, |i, c, group| {
        if let Some(sp) = subpaths.get_mut(i) {
            sp.extend(contours_to_path(c, group.iter().copied(), &arr.tidy).subpaths);
        }
    });
    (subpaths.into_iter().zip(shapes).flat_map(|(sp, s)| one(PathData::new(sp), s.key)).collect(), outcome)
}

/// The visible parts of `shapes`, joined where those with one key touch.
fn merge(woven: &Woven, arr: &Arrangement, shapes: &[Shape]) -> Found<Shape> {
    // The distinct keys in the order of the stack.
    let mut keys: Vec<u64> = vec![];
    let mut index: HashMap<u64, usize> = HashMap::new();
    let key_of: Vec<usize> = shapes
        .iter()
        .map(|s| {
            *index.entry(s.key).or_insert_with(|| {
                keys.push(s.key);
                keys.len() - 1
            })
        })
        .collect();
    let classes = classes(arr, |cover| key_of.get(*woven.order(cover).last()?).copied());
    let mut faces: Vec<Vec<PathData>> = vec![vec![]; keys.len()];
    let outcome = each_classified_group(
        arr,
        keys.len(),
        &classes,
        |c, owner| contour_trees(c, owner, false),
        |i, c, group| {
            if let Some(f) = faces.get_mut(i) {
                f.push(contours_to_path(c, group.iter().copied(), &arr.tidy));
            }
        },
    );
    (keys.into_iter().zip(faces).flat_map(|(k, f)| f.into_iter().flat_map(move |p| one(p, k))).collect(), outcome)
}

fn segments(p: &PathData) -> usize {
    p.subpaths.iter().map(|sp| sp.segment_count()).sum()
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}

/// How far from 0 a raised area may reach whatever the shapes are.
const AREA_REACH: f64 = 8_388_608.0;

/// How far from 0 the points and handles of a sweep may lie with its tolerance ([`eps_for`]) at its
/// least. The handles of a cubic that stays within a limit lie within five times that limit, so
/// those of a curve within [`AREA_REACH`] do not reach this.
const TOLERANCE_REACH: f64 = 7e7;

/// The largest coordinate of `path`, without its sign.
fn reach(path: &BezPath) -> f64 {
    let b = path.control_box();
    b.x0.abs().max(b.x1.abs()).max(b.y0.abs()).max(b.y1.abs())
}

/// The outline of `area`, cut off at `limit` from 0 along x and y: it covers the same points nearer
/// than that, and none of its handles lies farther than `handles`, which is at least `limit`. One that
/// the sweep refuses at any size stays as it is.
fn held_within(area: &PathData, limit: f64, handles: f64) -> BezPath {
    let path = fill_bezpath(area);
    if reach(&path) <= limit || eps_for([&path]).is_err() {
        return path;
    }
    let square = Rect::new(-limit, -limit, limit, limit);
    let mut out = BezPath::new();
    for sp in &area.subpaths {
        let path = fill_bezpath(&PathData::single(sp.clone()));
        if overlap(path.control_box(), square) {
            out.extend(held_along(&held_along(&path, limit, handles, |p| &mut p.x), limit, handles, |p| &mut p.y));
        }
    }
    out
}

/// `path`, one closed outline, with a straight line on the limit for each run of it past `limit` along
/// `axis`. The run and the line lie on one side of the limit, so nothing nearer changes sides. No
/// handle lies past `handles` along `axis`.
fn held_along(path: &BezPath, limit: f64, handles: f64, axis: fn(&mut Point) -> &mut f64) -> BezPath {
    let within = |mut p: Point, limit: f64| {
        let c = axis(&mut p);
        *c = c.clamp(-limit, limit);
        p
    };
    let held = |p: Point| within(p, limit);
    let mut out = BezPath::new();
    let mut last = None;
    for seg in path.segments() {
        if last.is_none() {
            let start = held(seg.start());
            out.move_to(start);
            last = Some(start);
        }
        let at = |t: f64| *axis(&mut seg.eval(t));
        // A curve that only touches a limit can lie past it by a rounding error.
        let outer = limit * (1.0 + 16.0 * f64::EPSILON);
        // Between these, `seg` stays on one side of each limit. A turn within the limits is no cut.
        let mut cuts = vec![0.0];
        for run in seg.extrema_ranges() {
            let mut crossings: Vec<f64> = [-outer, outer].into_iter().filter_map(|side| crossing(at, &run, side)).collect();
            crossings.sort_by(f64::total_cmp);
            cuts.extend(crossings);
            if run.end >= 1.0 || at(run.end).abs() > outer {
                cuts.push(run.end);
            }
        }
        for (&a, &b) in cuts.iter().zip(cuts.iter().skip(1)).filter(|(a, b)| a < b) {
            let end = held(if b < 1.0 { seg.eval(b) } else { seg.end() });
            if !matches!(seg, PathSeg::Line(_)) && at(0.5 * (a + b)).abs() <= outer {
                // The handles of a run within the limit can lie past `handles`. Those of its halves lie nearer to
                // the limit, so it is halved until they are within `handles` but for rounding.
                let mut runs = vec![(a, b)];
                while let Some((a, b)) = runs.pop() {
                    let c = seg.subsegment(a..b).to_cubic();
                    let (p1, p2) = (within(c.p1, handles), within(c.p2, handles));
                    let past = (c.p1 - p1).hypot().max((c.p2 - p2).hypot());
                    if past > 16.0 * f64::EPSILON * handles && b - a > 1e-9 {
                        let mid = 0.5 * (a + b);
                        runs.extend([(mid, b), (a, mid)]);
                    } else {
                        out.curve_to(p1, p2, if runs.is_empty() { end } else { held(c.p3) });
                    }
                }
            } else if last != Some(end) {
                out.line_to(end);
            }
            last = Some(end);
        }
    }
    if last.is_some() {
        out.close_path();
    }
    out
}

/// Where `at`, which only rises or only falls in `run`, passes `side`.
fn crossing(at: impl Fn(f64) -> f64, run: &Range<f64>, side: f64) -> Option<f64> {
    let (mut lo, mut hi) = (run.start, run.end);
    let below = at(lo) < side;
    if below == (at(hi) < side) {
        return None;
    }
    // Halving a range of doubles in 0..1 this often leaves nothing between its ends.
    for _ in 0..64 {
        let mid = 0.5 * (lo + hi);
        if (at(mid) < side) == below { lo = mid } else { hi = mid }
    }
    Some(hi)
}

/// Divide of `shapes` with open paths among them: the pieces that the paths cut, each split where
/// another shape is in front. A piece whose contour passes fail stays whole with its plain Divide
/// key. All pieces come from plain Divide when the paths are too many to cut with or
/// [`split_by_areas`] gives none. The outcome reports the map error first, then any error from a split it uses.
fn divide_with_open_paths(woven: &Woven, shapes: &[Shape], precision: f64) -> Found<Shape> {
    let (map, outcome, filled) = crate::planar::builder_capped(shapes, false, 0.0, precision, true);
    let split = if outcome == Err(PathOpsError::TooComplex) { None } else { split_by_areas(woven, shapes, &map.regions, precision) };
    let (pieces, splitting) = split.unwrap_or_else(|| (keyed(map.regions, shapes), Ok(())));
    (pieces, divide_outcome(outcome, filled, shapes).and(splitting))
}

/// `pieces` of `shapes`, each split where another shape is in front. A piece whose contour passes
/// fail stays whole with its plain Divide key, and the split comes with that error. `None` when a
/// sweep cannot build its map or there is too much to go through.
fn split_by_areas(woven: &Woven, shapes: &[Shape], pieces: &[Region], precision: f64) -> Option<Found<Shape>> {
    let areas: Vec<Option<(Rect, usize)>> = (0..woven.areas.len())
        .map(|a| {
            let r = woven.raised(a)?;
            Some((r.area.control_bounds()?, segments(&r.area)))
        })
        .collect();
    let (mut work, mut edges) = (0usize, 0usize);
    let mut out = vec![];
    let mut outcome = Ok(());
    for piece in pieces {
        let whole = || piece.top().and_then(|i| shapes.get(i)).map(|s| Shape::new(piece.path.clone(), FillRule::NonZero, s.key));
        let mut cover = piece.sources.clone();
        cover.sort_unstable();
        let bounds = piece.path.control_bounds();
        // The areas that reach over this piece. One shape over a piece is in front whatever is raised.
        let reaches = |a: &Option<(Rect, usize)>| a.zip(bounds).is_some_and(|((r, _), b)| overlap(r, b));
        let near: Vec<usize> = if cover.len() < 2 {
            vec![]
        } else {
            work = work.saturating_add(areas.len() / 16);
            if work > crate::SHAPE_BUILDER_MAX_SEGMENTS {
                return None;
            }
            areas.iter().enumerate().filter(|(_, a)| reaches(a)).map(|(i, _)| i).collect()
        };
        if near.is_empty() {
            out.extend(whole());
            continue;
        }
        work = near.iter().filter_map(|&a| areas.get(a).copied().flatten()).fold(work + segments(&piece.path), |t, (_, n)| t.saturating_add(n));
        if work > crate::SHAPE_BUILDER_MAX_SEGMENTS {
            return None;
        }
        let outlines = woven.with_areas(vec![(fill_bezpath(&piece.path), FillRule::NonZero)], near.iter().copied());
        // Never more than the limit is taken off: a sweep of more pieces than are left gives none.
        let arr = arrangement_within(outlines, precision, crate::SHAPE_BUILDER_MAX_MAP_EDGES - edges).ok()??;
        edges += arr.top.segment_indices().count();
        // The first input is the piece, and the others are the areas of `near`.
        let classes = classes(&arr, |inputs| {
            let (&0, over) = inputs.split_first()? else { return None };
            let areas = over.iter().filter_map(|i| near.get(i - 1)).map(|a| woven.shapes + a);
            let order = woven.order(&cover.iter().copied().chain(areas).collect::<Vec<_>>());
            cover.binary_search(order.last()?).ok()
        });
        let start = out.len();
        let split = each_classified_face(&arr, cover.len(), &classes, |i, c, group| {
            let path = contours_to_path(c, group.iter().copied(), &arr.tidy);
            let front = cover.get(i).and_then(|&i| shapes.get(i));
            out.extend(front.filter(|_| !path.is_empty()).map(|s| Shape::new(path, FillRule::NonZero, s.key)));
        });
        if let Err(error) = split {
            outcome = Err(error);
            out.truncate(start);
            out.extend(whole());
        }
    }
    Some((out, outcome))
}

#[cfg(test)]
mod tests;
