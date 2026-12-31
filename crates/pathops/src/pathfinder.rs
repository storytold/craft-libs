//! Illustrator's Pathfinder panel and Shape Builder regions, over an ordered stack of shapes
//! (index 0 = back-most, last = front-most).

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::sync::Arc;

use craft_geom::{FillRule, PathData, signed_area};
use kurbo::{BezPath, CubicBez, Line, ParamCurve, ParamCurveNearest, PathSeg, Point, Shape as _};
use linesweeper::topology::{ContourIdx, Contours, HalfOutputSegVec};

use crate::PathOpsError;
use crate::boolean::{
    Arrangement, DEFAULT_PRECISION, Multi, Seg, Tidy, all_contours_to_path, contours_to_path, eps_for, fill_bezpath, normalize_bez, segs_to_subpath,
    swept_again_to_path, to_seg, try_unite_all_with, unite_all, unite_all_with,
};

mod faces;
mod woven;

use faces::{Faces, Known, Rest};
pub use woven::{Raised, Weave, WovenSplit, pathfinder_woven, regions_woven, try_pathfinder_woven, try_regions_woven};

#[cfg(test)]
thread_local! {
    /// The faces [`Faces::new`] has gathered the contours of on this thread.
    static FACE_CONTOURS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The regions whose inside [`Known`] has looked for on this thread.
    static REGIONS_MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The pieces of contours whose points and edges [`Faces::unite`] has compared on this thread.
    static PIECES_COMPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The face outlines [`regions_of_within`] has built on this thread.
    static FACE_PATHS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A filled shape in a Pathfinder stack. `key` identifies its paint (e.g. a hashed fill colour);
/// results carry the key of the object whose paint they keep.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub path: PathData,
    pub rule: FillRule,
    pub key: u64,
}

impl Shape {
    pub fn new(path: PathData, rule: FillRule, key: u64) -> Self {
        Self { path, rule, key }
    }
}

/// Pathfinder panel and effect operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PathfinderOp {
    /// Shape mode: union of everything; result keeps the front-most key.
    Unite,
    /// Shape mode: back-most minus everything in front; keeps the back-most key.
    MinusFront,
    /// Shape mode: area covered by *all* shapes; keeps the front-most key.
    Intersect,
    /// Shape mode: area covered by an odd number of shapes; keeps the front-most key.
    Exclude,
    /// Split into every non-overlapping face; each face keeps the key of the front-most shape
    /// covering it.
    Divide,
    /// Remove hidden parts; one result per shape that remains visible (no merging).
    Trim,
    /// Trim, then merge touching/overlapping visible parts with the same key.
    Merge,
    /// Keep the visible parts of lower shapes that lie inside the front-most shape (which is removed).
    Crop,
    /// Split every edge at intersections; returns *open* paths keyed by the shape they bound.
    Outline,
    /// Front-most minus everything behind; keeps the front-most key.
    MinusBack,
    /// Effect only: the faces of the filled arrangement, each keyed by its front-most shape. For
    /// closed inputs these are [`PathfinderOp::Divide`]'s faces; an open path keeps its implicit
    /// closure here, where Divide treats it as a cutting edge. Hard Mix takes the highest of each
    /// CMYK channel of the shapes covering a face (Illustrator Effect → Pathfinder → Hard Mix);
    /// this crate holds no paint, so the caller mixes it from [`regions`], whose
    /// [`Region::sources`] lists those shapes back to front.
    HardMix,
    /// Effect only: the faces of the filled arrangement, as with [`PathfinderOp::HardMix`]. Soft
    /// Mix blends fills in CMYK bottom to top by a mixing rate the caller holds (Illustrator
    /// Effect → Pathfinder → Soft Mix), mixed from [`regions`].
    SoftMix,
}

/// One face of the planar arrangement of a set of shapes (Shape Builder / Live Paint face).
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    /// Face outline (outer contour plus holes, consistently oriented).
    pub path: PathData,
    /// Indices of the input shapes covering this face, the shape in front last. They are ascending,
    /// except that those of a face from [`regions_woven`] can be in another order, as its
    /// [`WovenSplit`] says.
    pub sources: Vec<usize>,
}

impl Region {
    /// Front-most covering shape (`None` only for an uncovered face, which regions never are).
    pub fn top(&self) -> Option<usize> {
        self.sources.last().copied()
    }
    /// Does the face contain `p`?
    pub fn contains(&self, p: Point) -> bool {
        self.path.to_bezpath().winding(p) != 0
    }
}

/// The faces that were found, and the error of the sweep or of a contour pass that failed, which leaves
/// some of the faces out.
pub(crate) type Found<T> = (Vec<T>, Result<(), PathOpsError>);

/// The arrangement of `shapes`, its faces refit to `precision` and its slivers thinner than it dropped.
fn arrangement(shapes: &[Shape], precision: f64) -> Option<Arrangement> {
    arrangement_of(outlines(shapes), precision).ok()
}

/// The closed outlines of `shapes`, each with its fill rule.
fn outlines(shapes: &[Shape]) -> Vec<(BezPath, FillRule)> {
    shapes.iter().map(|s| (fill_bezpath(&s.path), s.rule)).collect()
}

/// [`arrangement`] of closed outlines, or why the sweep refuses them.
fn arrangement_of(outlines: Vec<(BezPath, FillRule)>, precision: f64) -> Result<Arrangement, PathOpsError> {
    let mut arr = Arrangement::new(outlines)?;
    arr.refit_to(precision);
    Ok(arr)
}

/// Builds the arrangement within the edge and sweep work limits. A limit returns `Ok(None)`.
fn arrangement_within(outlines: Vec<(BezPath, FillRule)>, precision: f64, max_edges: usize) -> Result<Option<Arrangement>, PathOpsError> {
    let mut arr = match Arrangement::new_within(outlines, max_edges) {
        Ok(Some(arr)) => arr,
        Ok(None) | Err(PathOpsError::TooComplex) => return Ok(None),
        Err(error) => return Err(error),
    };
    arr.refit_to(precision);
    Ok(Some(arr))
}

/// The one item of `it`, if it has exactly one.
fn only(mut it: impl Iterator<Item = usize>) -> Option<usize> {
    let first = it.next()?;
    it.next().is_none().then_some(first)
}

fn one(path: PathData, key: u64) -> Vec<Shape> {
    if path.is_empty() { Vec::new() } else { vec![Shape::new(path, FillRule::NonZero, key)] }
}

/// Run a Pathfinder operation over `shapes` (back → front).
pub fn pathfinder(op: PathfinderOp, shapes: &[Shape]) -> Vec<Shape> {
    pathfinder_with(op, shapes, DEFAULT_PRECISION)
}

/// [`pathfinder_with`], or [`TooManyPieces`](crate::TooManyPieces) when Divide's open paths and the
/// shapes they cut have more than [`SHAPE_BUILDER_MAX_SEGMENTS`](crate::SHAPE_BUILDER_MAX_SEGMENTS)
/// segments, or the sweep cuts them into more than
/// [`SHAPE_BUILDER_MAX_MAP_EDGES`](crate::SHAPE_BUILDER_MAX_MAP_EDGES) pieces, or they exceed the
/// sweep's work budget. [`pathfinder_with`] then divides only the filled areas and leaves the open
/// paths out. Divide, Hard Mix and Soft Mix also return the error when the filled arrangement exceeds
/// its sweep or coverage limits.
pub fn try_pathfinder_with(op: PathfinderOp, shapes: &[Shape], precision: f64) -> Result<Vec<Shape>, crate::TooManyPieces> {
    if matches!(op, PathfinderOp::Divide | PathfinderOp::HardMix | PathfinderOp::SoftMix) {
        let precision = if precision.is_finite() && precision > 0.0 { precision } else { DEFAULT_PRECISION };
        let (faces, outcome) = if op == PathfinderOp::Divide && crate::has_open_path(shapes) {
            divide_with_open_paths(shapes, precision, false)
        } else {
            pathfinder_checked(op, shapes, precision)
        };
        return if outcome == Err(PathOpsError::TooComplex) { Err(crate::TooManyPieces) } else { Ok(faces) };
    }
    Ok(pathfinder_with(op, shapes, precision))
}

/// Divide with open cutting edges and report the outcome of the full map.
fn divide_with_open_paths(shapes: &[Shape], precision: f64, fallback: bool) -> Found<Shape> {
    let (arrangement, map, filled) = crate::planar::builder_capped(shapes, false, 0.0, precision, fallback);
    (keyed(arrangement.regions, shapes), divide_outcome(map, filled, shapes))
}

/// The outcome of Divide with open paths: `map` is that of the map of the paths, and `filled` that of the
/// filled areas when they stand in for it. For a map that is too complex, coordinate errors and
/// missing filled areas are reported first.
fn divide_outcome(map: Result<(), PathOpsError>, filled: Option<Result<(), PathOpsError>>, shapes: &[Shape]) -> Result<(), PathOpsError> {
    match (map, filled) {
        (Ok(()), Some(filled)) => filled,
        // The coordinates of paths past the size limit are not checked before.
        (Err(PathOpsError::TooComplex), Some(filled)) => eps_for(outlines(shapes).iter().map(|(path, _)| path)).and(filled).and(map),
        _ => map,
    }
}

/// `regions` as shapes with the key of the shape in front of each.
fn keyed(regions: Vec<Region>, shapes: &[Shape]) -> Vec<Shape> {
    regions
        .into_iter()
        .filter_map(|r| {
            let key = shapes.get(r.top()?)?.key;
            Some(Shape::new(r.path, FillRule::NonZero, key))
        })
        .collect()
}

/// [`pathfinder`] at Pathfinder Options › Precision: results are refit to within `precision`
/// (document units) and pieces thinner than it are dropped. A smaller value follows the inputs more
/// closely. A value that isn't positive and finite is [`DEFAULT_PRECISION`].
pub fn pathfinder_with(op: PathfinderOp, shapes: &[Shape], precision: f64) -> Vec<Shape> {
    let precision = if precision.is_finite() && precision > 0.0 { precision } else { DEFAULT_PRECISION };
    let Some(front) = shapes.last() else { return Vec::new() };
    if op == PathfinderOp::Unite {
        let v: Vec<(&PathData, FillRule)> = shapes.iter().map(|s| (&s.path, s.rule)).collect();
        return one(unite_all_with(&v, precision), front.key);
    }
    if op == PathfinderOp::Divide && crate::has_open_path(shapes) {
        return divide_with_open_paths(shapes, precision, true).0;
    }
    pathfinder_checked(op, shapes, precision).0
}

/// The faces an operation gives, or its error. When the map is too complex, the faces of the filled
/// areas stand, unless there are none.
fn found_faces(faces: Vec<Shape>, outcome: Result<(), PathOpsError>) -> Result<Vec<Shape>, PathOpsError> {
    match outcome {
        Err(PathOpsError::TooComplex) if !faces.is_empty() => Ok(faces),
        _ => outcome.map(|()| faces),
    }
}

/// [`pathfinder_with`] at a positive and finite `precision`, and why shapes are missing when they cannot
/// all be combined. Unite gives nothing when one of the shapes is refused.
fn pathfinder_checked(op: PathfinderOp, shapes: &[Shape], precision: f64) -> Found<Shape> {
    let n = shapes.len();
    let (Some(back_key), Some(front_key)) = (shapes.first().map(|s| s.key), shapes.last().map(|s| s.key)) else {
        return (Vec::new(), Ok(()));
    };
    // The one shape of an operation that gives a single one.
    let whole = |path: Result<PathData, PathOpsError>, key: u64| match path {
        Ok(path) => (one(path, key), Ok(())),
        Err(e) => (Vec::new(), Err(e)),
    };
    let unite = || {
        let v: Vec<(&PathData, FillRule)> = shapes.iter().map(|s| (&s.path, s.rule)).collect();
        whole(try_unite_all_with(&v, precision), front_key)
    };
    // Unite doesn't need the arrangement.
    if op == PathfinderOp::Unite {
        return unite();
    }
    // Open paths are cutting edges for Divide; the filled-only operations keep their
    // implicit closure. Reuse Shape Builder's bounded planar map and its fallback.
    if op == PathfinderOp::Divide && crate::has_open_path(shapes) {
        return divide_with_open_paths(shapes, precision, true);
    }
    let arr = match arrangement_of(outlines(shapes), precision) {
        Ok(arr) => arr,
        Err(e) => return (Vec::new(), Err(e)),
    };
    let p = &arr.tidy;
    let area = |contours: Result<Contours, PathOpsError>, key: u64| whole(contours.map(|c| all_contours_to_path(&c, p)), key);
    match op {
        PathfinderOp::Unite => unite(),
        // The tests read the covering inputs straight off the windings ([`Arrangement::covered`]);
        // each is the coverage-mask test in its comment.
        // m[0] && !m[1..].any()
        PathfinderOp::MinusFront => area(arr.contours_where(|w| only(arr.covered(w)) == Some(0)), back_key),
        // m[n - 1] && !m[..n - 1].any()
        PathfinderOp::MinusBack => area(arr.contours_where(|w| only(arr.covered(w)) == Some(n - 1)), front_key),
        // m.all()
        PathfinderOp::Intersect => area(arr.contours_where(|w| arr.covered(w).count() == n), front_key),
        // m.count() is odd
        PathfinderOp::Exclude => area(arr.contours_where(|w| arr.covered(w).count() % 2 == 1), front_key),
        PathfinderOp::Divide | PathfinderOp::HardMix | PathfinderOp::SoftMix => {
            let (faces, outcome) = regions_found(&arr);
            (keyed(faces, shapes), outcome)
        }
        // topmost(m) == Some(i)
        PathfinderOp::Trim => {
            let mut subpaths = vec![Vec::new(); n];
            let outcome = each_classified_face(&arr, n, &arr.top.map_sides(|w| arr.covered(w).next_back()), |i, c, group| {
                if let Some(sp) = subpaths.get_mut(i) {
                    let p = contours_to_path(c, group.iter().copied(), &arr.tidy);
                    sp.extend(p.subpaths);
                }
            });
            let parts = subpaths.into_iter().zip(shapes).filter(|(sp, _)| !sp.is_empty());
            (parts.flat_map(|(sp, s)| one(PathData::new(sp), s.key)).collect(), outcome)
        }
        PathfinderOp::Merge => {
            // The distinct keys in first-seen order, and the index in `keys` of each shape's key.
            let mut keys: Vec<u64> = Vec::new();
            let mut index: HashMap<u64, usize> = HashMap::new();
            let class: Vec<usize> = shapes
                .iter()
                .map(|s| {
                    *index.entry(s.key).or_insert_with(|| {
                        keys.push(s.key);
                        keys.len() - 1
                    })
                })
                .collect();
            // topmost(m) is a shape with key k; a same-key island in a hole stays with the
            // contour around it, as `Contours::grouped` keeps it.
            let mut faces: Vec<Vec<PathData>> = vec![Vec::new(); keys.len()];
            let outcome = each_classified_group(
                &arr,
                keys.len(),
                &arr.top.map_sides(|w| arr.covered(w).next_back().and_then(|t| class.get(t).copied())),
                |c, owner| contour_trees(c, owner, false),
                |i, c, group| {
                    if let Some(f) = faces.get_mut(i) {
                        f.push(contours_to_path(c, group.iter().copied(), p));
                    }
                },
            );
            (keys.into_iter().zip(faces).flat_map(|(k, fs)| fs.into_iter().flat_map(move |f| one(f, k))).collect(), outcome)
        }
        PathfinderOp::Crop => {
            if n < 2 {
                return (Vec::new(), Ok(()));
            }
            let mut subpaths = vec![Vec::new(); n - 1];
            let outcome = each_classified_face(
                &arr,
                n - 1,
                &arr.top.map_sides(|w| {
                    let mut c = arr.covered(w).rev();
                    if c.next() == Some(n - 1) { c.next() } else { None }
                }),
                |i, c, group| {
                    if let Some(sp) = subpaths.get_mut(i) {
                        let p = contours_to_path(c, group.iter().copied(), &arr.tidy);
                        sp.extend(p.subpaths);
                    }
                },
            );
            let parts = subpaths.into_iter().zip(shapes).filter(|(sp, _)| !sp.is_empty());
            (parts.flat_map(|(sp, s)| one(PathData::new(sp), s.key)).collect(), outcome)
        }
        PathfinderOp::Outline => (outline_edges(&arr, shapes, precision), Ok(())),
    }
}

/// The faces of `arr`, each distinct coverage mask's in turn (sorted), each face an outer contour
/// and the holes of its mask directly inside it ([`face_groups`]). The faces of a mask whose contour
/// pass fails are missing ([`regions_found`]).
fn regions_of(arr: &Arrangement) -> Vec<Region> {
    regions_found(arr).0
}

/// [`regions_of`] with the outcome of the contour passes. A coverage limit returns [`PathOpsError::TooComplex`].
fn regions_found(arr: &Arrangement) -> Found<Region> {
    regions_of_within(arr, usize::MAX).unwrap_or((Vec::new(), Err(PathOpsError::TooComplex)))
}

/// [`regions_found`] while there are at most `limit` faces: `None` as soon as one more is found,
/// without building the faces after it. A coverage limit also returns `None`.
fn regions_of_within(arr: &Arrangement, limit: usize) -> Option<Found<Region>> {
    let (masks, sides) = coverages_within(arr, MAX_MASK_WORK, MAX_MASK_ENTRIES)?;
    let mut faces: Vec<Vec<PathData>> = vec![Vec::new(); masks.len()];
    let mut found = 0usize;
    let walk = each_classified_group_until(arr, masks.len(), &sides, face_groups, |m, c, group| {
        #[cfg(test)]
        FACE_PATHS.with(|n| n.set(n.get() + 1));
        let path = contours_to_path(c, group.iter().copied(), &arr.tidy);
        if path.is_empty() {
            return ControlFlow::Continue(());
        }
        found += 1;
        if found > limit {
            return ControlFlow::Break(());
        }
        if let Some(f) = faces.get_mut(m) {
            f.push(path);
        }
        ControlFlow::Continue(())
    });
    let ControlFlow::Continue(outcome) = walk else { return None };
    let mut out = Vec::new();
    for (sources, paths) in masks.into_iter().zip(faces) {
        let mut paths = paths.into_iter().filter(|p| !p.is_empty());
        if let Some(last) = paths.next_back() {
            out.extend(paths.map(|path| Region { path, sources: sources.clone() }));
            out.push(Region { path: last, sources });
        }
    }
    Some((out, outcome))
}

/// The class of the face on the clockwise side of each half-edge of an arrangement
/// ([`Topology::map_sides`](linesweeper::Topology::map_sides)), `None` for a face in no class. It
/// is found once for all the contour passes: a class costs the number of inputs over the face, and
/// each pass asks for it several times per edge.
type Sides = HalfOutputSegVec<Option<usize>>;

/// All distinct non-empty coverages that occur next to some edge of `arr`, each as the inputs it
/// covers (ascending, as [`Arrangement::covered`] gives them), in the order of their masks sorted,
/// and the index of the one on each side of every edge.
fn coverages(arr: &Arrangement) -> (Vec<Vec<usize>>, Sides) {
    let mut ids = CoverIds::new(vec![]);
    let sides = arr.top.map_sides(|w| ids.add(arr, w));
    sorted_coverages(arr, ids, sides)
}

/// Maximum number of winding entries for a region walk. An empty side counts as one entry.
const MAX_MASK_WORK: usize = 1 << 26;

/// Maximum number of input indices in the distinct coverage lists for a region walk.
const MAX_MASK_ENTRIES: usize = 1 << 24;

/// Returns `None` before a region walk if the coverage table exceeds either limit.
fn coverages_within(arr: &Arrangement, mut work: usize, mut entries: usize) -> Option<(Vec<Vec<usize>>, Sides)> {
    let mut ids = CoverIds::new(vec![]);
    let mut refused = false;
    let sides = arr.top.map_sides(|w| {
        if refused {
            return None;
        }
        let n = w.iter().count();
        let Some(left) = work.checked_sub(n.max(1)) else {
            refused = true;
            return None;
        };
        work = left;
        // Only a new list needs storage. Check its size before allocating it.
        if n > entries && arr.covered(w).count() > entries {
            let known = ids.of(arr, w);
            refused = known.is_none();
            return known;
        }
        let before = ids.lists.len();
        let i = ids.add(arr, w)?;
        if ids.lists.len() > before {
            entries -= ids.lists[i].len();
        }
        Some(i)
    });
    (!refused).then(|| sorted_coverages(arr, ids, sides))
}

fn sorted_coverages(arr: &Arrangement, ids: CoverIds, mut sides: Sides) -> (Vec<Vec<usize>>, Sides) {
    // Masks sort by the first input only one of them covers: the one without it comes first. That
    // input is the smaller of the first two entries that differ, or the next entry of the longer
    // list where the shorter one ends.
    let mut masks: Vec<(usize, Vec<usize>)> = ids.lists.into_iter().enumerate().collect();
    masks.sort_unstable_by(|(_, a), (_, b)| a.iter().map(Reverse).cmp(b.iter().map(Reverse)));
    let mut places = vec![None; masks.len()];
    for (place, (found, _)) in masks.iter().enumerate() {
        places[*found] = Some(place);
    }
    renumber(arr, &mut sides, &places);
    (masks.into_iter().map(|(_, mask)| mask).collect(), sides)
}

/// Replaces each class in `sides` by its entry in `classes`.
fn renumber(arr: &Arrangement, sides: &mut Sides, classes: &[Option<usize>]) {
    for s in arr.top.segment_indices() {
        for h in [s.first_half(), s.second_half()] {
            sides[h] = sides[h].and_then(|i| classes.get(i).copied().flatten());
        }
    }
}

/// The most edges that the contour passes over parts of failed batches go through in one walk
/// ([`each_classified_face`]), counting even the segments removed by merging for each pass.
const MAX_EDGES_WALKED_AGAIN: usize = 1 << 24;

/// How many contour passes over `arr` stay within [`MAX_EDGES_WALKED_AGAIN`].
fn repeat_pass_limit(arr: &Arrangement) -> usize {
    MAX_EDGES_WALKED_AGAIN / arr.top.orig_seg.len().max(1)
}

/// Calls `f` with each face of `arr` that `sides` puts in one of the classes `0..num_classes`: the
/// index of its class, the contour pass it is in, and its contours, an outer contour and the holes
/// of its class directly inside it ([`face_groups`]). Each class's faces come in the order of that
/// class's own contour pass.
///
/// A contour pass walks the whole arrangement, so one pass per class would cost classes × edges
/// (two blends crossing make thousands of each).
/// Instead the classes go into batches whose faces share no vertex (so no edge either): one pass
/// per batch walks each face's contours exactly as its own class's pass would, and the class a
/// contour bounds is the one of its batch at its first point.
///
/// A pass fails for the whole batch when the windings around a point contradict each other. Each half
/// of the batch then gets a pass of its own, down to a single class, so that one bad class costs a
/// number of passes that grows with the logarithm of the size of its batch. A class whose own pass
/// fails has no faces, and neither has one left over when these passes have gone through
/// [`MAX_EDGES_WALKED_AGAIN`]. The walk goes on to the others and gives the error at the end.
fn each_classified_face(
    arr: &Arrangement,
    num_classes: usize,
    sides: &Sides,
    f: impl FnMut(usize, &Contours, &[ContourIdx]),
) -> Result<(), PathOpsError> {
    each_classified_group(arr, num_classes, sides, face_groups, f)
}

/// [`each_classified_face`] with each contour pass split into groups by `group` instead of
/// [`face_groups`]: `group` gets a pass and the class of each of its contours.
fn each_classified_group(
    arr: &Arrangement,
    num_classes: usize,
    sides: &Sides,
    group: impl Fn(&Contours, &[usize]) -> Vec<(usize, Vec<ContourIdx>)>,
    mut f: impl FnMut(usize, &Contours, &[ContourIdx]),
) -> Result<(), PathOpsError> {
    let walk = each_classified_group_until(arr, num_classes, sides, group, |m, c, group| {
        f(m, c, group);
        ControlFlow::Continue(())
    });
    match walk {
        ControlFlow::Continue(outcome) => outcome,
        ControlFlow::Break(()) => Ok(()),
    }
}

/// [`each_classified_group`] until `f` breaks: no group after that one is walked. A walk that does not
/// break gives the outcome of its passes.
fn each_classified_group_until(
    arr: &Arrangement,
    num_classes: usize,
    sides: &Sides,
    group: impl Fn(&Contours, &[usize]) -> Vec<(usize, Vec<ContourIdx>)>,
    mut f: impl FnMut(usize, &Contours, &[ContourIdx]) -> ControlFlow<()>,
) -> ControlFlow<(), Result<(), PathOpsError>> {
    let mut outcome = Ok(());
    if num_classes == 0 {
        return ControlFlow::Continue(outcome);
    }
    let top = &arr.top;
    // The classes of the faces around each vertex.
    let mut around: HashMap<(u64, u64), Vec<usize>> = HashMap::new();
    for s in top.segment_indices() {
        let beside = [sides[s.first_half()], sides[s.second_half()]];
        for end in [s.first_half(), s.second_half()] {
            let at = around.entry(vertex_key(top.point(end).to_kurbo())).or_default();
            for m in beside.into_iter().flatten() {
                if !at.contains(&m) {
                    at.push(m);
                }
            }
        }
    }
    let mut present = vec![false; num_classes];
    let mut near = vec![Vec::new(); num_classes];
    for at in around.values() {
        for &a in at {
            present[a] = true;
            near[a].extend(at.iter().copied().filter(|&b| b != a));
        }
    }
    // Greedy colouring: each class takes the first batch none of its neighbours is in.
    let mut batch = vec![usize::MAX; num_classes];
    let mut batches = 0;
    for (m, _) in present.into_iter().enumerate().filter(|&(_, has_face)| has_face) {
        let mut taken = vec![false; batches];
        for &n in &near[m] {
            if let Some(t) = taken.get_mut(batch[n]) {
                *t = true;
            }
        }
        batch[m] = taken.iter().position(|t| !t).unwrap_or(batches);
        batches = batches.max(batch[m] + 1);
    }
    // The classes of each batch still to walk, the next one last, and whether they are part of a batch
    // that failed.
    let mut left = vec![(Vec::new(), false); batches];
    for (m, &b) in batch.iter().enumerate() {
        if b != usize::MAX {
            left[batches - 1 - b].0.push(m);
        }
    }
    let mut again = repeat_pass_limit(arr);
    let mut walked = vec![false; num_classes];
    while let Some((mut classes, part)) = left.pop() {
        if part {
            let Some(n) = again.checked_sub(1) else {
                outcome = Err(PathOpsError::Degenerate);
                continue;
            };
            again = n;
        }
        for &m in &classes {
            walked[m] = true;
        }
        let owned = arr.contours_by_side(|h| sides[h].is_some_and(|m| walked[m])).ok().and_then(|c| {
            let owner: Option<Vec<usize>> = c
                .contours()
                .map(|ct| {
                    if let [m] = classes[..] {
                        return Some(m);
                    }
                    let Some(kurbo::PathEl::MoveTo(p)) = ct.path.elements().first() else { return None };
                    around.get(&vertex_key(*p))?.iter().copied().find(|&m| walked[m])
                })
                .collect();
            Some((c, owner?))
        });
        for &m in &classes {
            walked[m] = false;
        }
        let Some((c, owner)) = owned else {
            if classes.len() > 1 {
                let half = classes.split_off(classes.len() / 2);
                left.extend([(half, true), (classes, true)]);
            } else {
                outcome = Err(PathOpsError::Degenerate);
            }
            continue;
        };
        for (m, g) in group(&c, &owner) {
            if f(m, &c, &g).is_break() {
                return ControlFlow::Break(());
            }
        }
    }
    ControlFlow::Continue(outcome)
}

/// Lists of inputs, each ascending as [`Arrangement::covered`] gives them, found by the inputs
/// that cover a winding.
struct CoverIds {
    /// The indices in `lists` of the lists with each hash ([`CoverIds::hash`]).
    by_hash: HashMap<u64, Vec<usize>>,
    lists: Vec<Vec<usize>>,
}

impl CoverIds {
    fn new(lists: Vec<Vec<usize>>) -> Self {
        let mut by_hash: HashMap<u64, Vec<usize>> = HashMap::new();
        for (i, l) in lists.iter().enumerate() {
            by_hash.entry(Self::hash(l.iter().copied())).or_default().push(i);
        }
        Self { by_hash, lists }
    }

    fn hash(inputs: impl Iterator<Item = usize>) -> u64 {
        inputs.fold(0xcbf2_9ce4_8422_2325, |h, i| (h ^ i as u64).wrapping_mul(0x0000_0100_0000_01b3).rotate_left(29))
    }

    /// [`Self::of`], with the list of the inputs that cover winding `w` added when it is not one of
    /// them. `None` when no input covers it.
    fn add(&mut self, arr: &Arrangement, w: &Multi) -> Option<usize> {
        if let Some(i) = self.of(arr, w) {
            return Some(i);
        }
        let list: Vec<usize> = arr.covered(w).collect();
        if list.is_empty() {
            return None;
        }
        let i = self.lists.len();
        self.by_hash.entry(Self::hash(list.iter().copied())).or_default().push(i);
        self.lists.push(list);
        Some(i)
    }

    /// The index of `list`, if it is one of them.
    fn find(&self, list: &[usize]) -> Option<usize> {
        let same = |&&i: &&usize| self.lists.get(i).is_some_and(|l| l == list);
        self.by_hash.get(&Self::hash(list.iter().copied()))?.iter().find(same).copied()
    }

    /// The index of the list of the inputs that cover winding `w`, if it is one of them.
    fn of(&self, arr: &Arrangement, w: &Multi) -> Option<usize> {
        let same = |&&i: &&usize| self.lists.get(i).is_some_and(|l| arr.covered(w).eq(l.iter().copied()));
        self.by_hash.get(&Self::hash(arr.covered(w)))?.iter().find(same).copied()
    }
}

/// Splits a contour pass into faces: each face is an outer contour plus the holes of the same mask
/// directly inside it (`owner` gives each contour's mask). A hole belongs under the nearest
/// enclosing contour of its mask, as in that mask's own pass; an outer contour always starts a face
/// of its own, even inside a hole of its mask (an island left in a cutout is a separate face, not
/// part of the frame around it).
///
/// The sweep's tree of contours is wrong where it cut a loop off a contour at a point the contour
/// visits twice and the loop isn't nested in it: two holes touching at a point (the second comes
/// out an island inside the first), or an outer contour touching its own hole (it comes out an
/// island inside the hole). Such a loop winds the same way as the contour it was cut from, against
/// its flag ([`Contour::outer`](linesweeper::topology::Contour::outer)), and the pass is then
/// grouped by where the contours lie instead ([`face_groups_by_winding`]).
fn face_groups(c: &Contours, owner: &[usize]) -> Vec<(usize, Vec<ContourIdx>)> {
    let areas: Vec<f64> = c.contours().map(|ct| signed_area(&ct.path)).collect();
    if c.contours().zip(&areas).any(|(ct, &a)| ct.outer != (a > 0.0)) {
        return face_groups_by_winding(c, owner, &areas);
    }
    contour_trees(c, owner, true)
}

/// Groups a contour pass by the sweep's tree, within each mask (`owner` gives each contour's
/// mask): a contour goes under the nearest enclosing contour of its mask, and each contour with
/// none starts a group, with every contour under it in depth-first order. With `islands_apart`,
/// an outer contour also starts a group of its own ([`face_groups`]); without it, each group is
/// what [`Contours::grouped`] gives for a pass of that mask alone.
fn contour_trees(c: &Contours, owner: &[usize], islands_apart: bool) -> Vec<(usize, Vec<ContourIdx>)> {
    let mut children = vec![Vec::new(); owner.len()];
    let mut roots = Vec::new();
    for (i, &m) in owner.iter().enumerate() {
        let ct = &c[ContourIdx(i)];
        let mut up = if islands_apart && ct.outer { None } else { ct.parent };
        while let Some(p) = up.filter(|p| owner.get(p.0) != Some(&m)) {
            up = c[p].parent;
        }
        match up {
            Some(p) => children[p.0].push(i),
            None => roots.push(i),
        }
    }
    roots
        .into_iter()
        .map(|r| {
            let mut group = Vec::new();
            let mut stack = vec![r];
            while let Some(i) = stack.pop() {
                group.push(ContourIdx(i));
                stack.extend(children[i].iter().rev());
            }
            (owner[r], group)
        })
        .collect()
}

/// [`face_groups`] without the sweep's tree: each hole (a contour whose area in `areas` isn't
/// positive) goes with the smallest outer contour of its mask around it, and each outer contour,
/// or hole with none around it, starts a face. Faces come in the order of their first contour,
/// each with its contours in pass order.
fn face_groups_by_winding(c: &Contours, owner: &[usize], areas: &[f64]) -> Vec<(usize, Vec<ContourIdx>)> {
    let boxes: Vec<kurbo::Rect> = c.contours().map(|ct| ct.path.bounding_box()).collect();
    let outer = |i: usize| areas.get(i).is_some_and(|&a| a > 0.0);
    let mut root: Vec<usize> = (0..owner.len()).collect();
    for (i, ct) in c.contours().enumerate() {
        // Contours of one mask share no edge, so the middle of a hole's first piece is strictly
        // inside or outside each outer contour of its mask.
        let (false, Some(p), Some(b)) = (outer(i), ct.path.segments().next().map(|s| s.eval(0.5)), boxes.get(i)) else {
            continue;
        };
        let around = c
            .contours()
            .enumerate()
            .filter(|&(j, o)| {
                outer(j) && owner.get(j) == owner.get(i) && boxes.get(j).is_some_and(|bj| bj.union(*b) == *bj) && o.path.winding(p) != 0
            })
            .min_by(|(j, _), (k, _)| areas.get(*j).unwrap_or(&f64::INFINITY).total_cmp(areas.get(*k).unwrap_or(&f64::INFINITY)))
            .map(|(j, _)| j);
        if let (Some(j), Some(r)) = (around, root.get_mut(i)) {
            *r = j;
        }
    }
    let mut slot: Vec<Option<usize>> = vec![None; owner.len()];
    let mut groups: Vec<(usize, Vec<ContourIdx>)> = Vec::new();
    for (i, &r) in root.iter().enumerate() {
        let (Some(s), Some(&m)) = (slot.get_mut(r), owner.get(r)) else { continue };
        let k = *s.get_or_insert_with(|| {
            groups.push((m, Vec::new()));
            groups.len() - 1
        });
        if let Some((_, g)) = groups.get_mut(k) {
            g.push(ContourIdx(i));
        }
    }
    groups
}

/// A point as a map key (the arrangement's vertices are exact).
fn vertex_key(p: Point) -> (u64, u64) {
    (p.x.to_bits(), p.y.to_bits())
}

/// All faces of the planar arrangement of `shapes` (every area covered by at least one shape,
/// split wherever coverage changes).
pub fn regions(shapes: &[Shape]) -> Vec<Region> {
    regions_with(shapes, DEFAULT_PRECISION)
}

/// [`regions`] refit to `precision`.
pub fn regions_with(shapes: &[Shape], precision: f64) -> Vec<Region> {
    arrangement(shapes, precision).map(|a| regions_of(&a)).unwrap_or_default()
}

/// [`regions_with`] with the sweep or contour error, if any. A work, storage or edge limit returns `None`.
pub(crate) fn regions_capped(shapes: &[Shape], precision: f64, max_edges: usize) -> Option<Found<Region>> {
    regions_capped_with_sweep(shapes, precision, max_edges, None)
}

/// Returns the capped regions and, when requested, saves the sweep they come from.
pub(crate) fn regions_capped_with_sweep(
    shapes: &[Shape],
    precision: f64,
    max_edges: usize,
    sweep: Option<&mut FilledSweep>,
) -> Option<Found<Region>> {
    let a = match arrangement_within(outlines(shapes), precision, max_edges) {
        Ok(within) => within?,
        Err(error) => return Some((Vec::new(), Err(error))),
    };
    let regions = regions_of_within(&a, usize::MAX);
    if let Some(sweep) = sweep {
        *sweep = FilledSweep::new(a, shapes);
    }
    regions
}

/// The areas of [`regions_capped`], or `None` as well when one is missing because its contour pass
/// failed, or an outline runs through one of them ([`own_edges_inside`]): the areas are then not all
/// bounded by edges. `sweep`, when given, becomes the sweep they come from.
pub(crate) fn undivided_regions(shapes: &[Shape], precision: f64, max_edges: usize, sweep: Option<&mut FilledSweep>) -> Option<Vec<Region>> {
    let a = arrangement_within(outlines(shapes), precision, max_edges).ok()??;
    let regions = if own_edges_inside(&a) {
        None
    } else {
        regions_of_within(&a, usize::MAX).and_then(|(regions, outcome)| outcome.is_ok().then_some(regions))
    };
    if let Some(sweep) = sweep {
        *sweep = FilledSweep::new(a, shapes);
    }
    regions
}

/// The sweep of the shapes' filled areas that a Shape Builder map was made from, which
/// [`shape_builder_with_sweep`](crate::shape_builder_with_sweep) gives. [`FaceMerger::with_sweep`]
/// takes it, so that the merges of the map's faces do not sweep the shapes again. It is empty when
/// the map was made without such a sweep, as with open paths or closed gaps.
#[derive(Clone, Default)]
pub struct FilledSweep {
    pub(crate) arr: Option<Arc<Arrangement>>,
    inputs: Arc<[(PathData, FillRule)]>,
}

impl FilledSweep {
    fn new(arr: Arrangement, shapes: &[Shape]) -> Self {
        Self { arr: Some(Arc::new(arr)), inputs: shapes.iter().map(|s| (s.path.clone(), s.rule)).collect() }
    }
}

impl std::fmt::Debug for FilledSweep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("FilledSweep").field(&self.arr.as_ref().map(|a| a.rules.len())).finish()
    }
}

/// Does an edge of `arr` have the same shapes filling both its sides and a different winding of a
/// non-zero filled one, as where its path crosses itself? The faces of `arr`, split only where the
/// coverage changes, run across such an edge. An edge where two subpaths lie on top of each other
/// doesn't count when it makes no difference to any fill: the winding is the same on both its
/// sides, or differs by an even number in an even-odd path.
fn own_edges_inside(arr: &Arrangement) -> bool {
    let non_zero = |(i, _): &(usize, i32)| arr.rules.get(*i) == Some(&FillRule::NonZero);
    arr.top.segment_indices().any(|s| {
        let h = s.first_half();
        let (a, b) = (arr.top.winding_clockwise(h), arr.top.winding_counter_clockwise(h));
        a != b && arr.covered(a).eq(arr.covered(b)) && !a.iter().filter(non_zero).eq(b.iter().filter(non_zero))
    })
}

/// [`regions`] when there are at most `limit` of them; `None` when there are more, found as soon
/// as the face past `limit` is built. A sweep or coverage limit also returns `None`.
/// Faces from a failed contour pass are left out and do not count toward `limit`.
pub fn regions_within(shapes: &[Shape], limit: usize) -> Option<Vec<Region>> {
    match arrangement_of(outlines(shapes), DEFAULT_PRECISION) {
        Ok(a) => regions_of_within(&a, limit).map(|(regions, _)| regions),
        Err(PathOpsError::TooComplex) => None,
        Err(_) => Some(Vec::new()),
    }
}

/// The face of [`regions`] under `point`, if any. [`shape_builder`](crate::shape_builder)'s regions
/// can be smaller, where an outline runs through a face.
pub fn region_at(shapes: &[Shape], point: Point) -> Option<Region> {
    regions(shapes).into_iter().find(|r| r.contains(point))
}

/// Merge Shape Builder regions into one path (their union).
pub fn merge_regions(regions: &[&Region]) -> PathData {
    let v: Vec<(&PathData, FillRule)> = regions.iter().map(|r| (&r.path, FillRule::NonZero)).collect();
    unite_all(&v)
}

/// Merges faces of the planar arrangement of a set of shapes (as [`regions`] gives them) into one
/// path, from the arrangement itself, made once for every merge of the set: the faces' contours
/// share their edges, so the edges between merged faces vanish (when two faces' copies of an edge
/// differ in a merge, every point within 16 eps of a point kept before it moves onto that point
/// first, in that merge and every later one). Uniting the faces' tidied
/// outlines ([`merge_regions`]) could leave those edges in, as a hairline gap or a spur, where
/// neighbouring faces' outlines had been refit apart. Shapes with open paths (faces lines cut, as
/// [`shape_builder`](crate::shape_builder) gives them) merge in their planar map the same way
/// (#893), and so do faces with a gap closed paths enclose, which no shape covers (#1691), and
/// faces of shapes that cross themselves (vectorcraft#12847) or touch at a point inside another
/// shape (vectorcraft#15023). Either falls back to
/// [`merge_regions`] when it can't place a face.
pub struct FaceMerger {
    /// The arrangement (`None`: open paths, or the sweep failed) and the number of shapes.
    arr: Option<Arc<Arrangement>>,
    shapes: usize,
    /// Whether the planar map can split the arrangement's faces ([`own_edges_inside`]).
    divided: bool,
    /// The shapes, and their planar map once a merge has needed it (open paths, or a gap).
    lines: Option<(Vec<Shape>, std::cell::OnceCell<Option<crate::planar::Map>>)>,
    /// With `arr`, the map of the edges that bound filled regions, once a merge has needed it.
    filled: std::cell::OnceCell<Option<crate::planar::Map>>,
    /// What [`touching`](Self::touching) gives, once a merge has needed it.
    touching: std::cell::OnceCell<bool>,
    /// Whether every merge moves the points of the faces' contours together first: set from the
    /// first merge in which two copies of an edge differ on (`unite_faces`).
    snap: std::cell::Cell<bool>,
    /// With `arr`, its faces, once a merge has needed them.
    faces: std::cell::OnceCell<Faces>,
    /// What the merges found out about the regions they were given.
    known: std::cell::RefCell<Known>,
}

impl FaceMerger {
    /// Builds a merger that sweeps the shapes as given, without adding gap bridges.
    pub fn new(shapes: &[Shape]) -> Self {
        Self::with_bridges(shapes, shapes, &FilledSweep::default())
    }

    /// `shapes` are `inputs` and any temporary bridges across their gaps. `sweep` is theirs, or empty.
    fn with_bridges(inputs: &[Shape], shapes: &[Shape], sweep: &FilledSweep) -> Self {
        let has_open = crate::has_open_path(shapes);
        // The Shape Builder's faces come from the planar map only up to its cap, which counts the
        // inputs' segments without the bridges'.
        let segments: usize = inputs.iter().flat_map(|s| &s.path.subpaths).map(|sp| sp.segment_count()).sum();
        let lines = (segments <= crate::SHAPE_BUILDER_MAX_SEGMENTS).then(|| (shapes.to_vec(), std::cell::OnceCell::new()));
        let arr = if has_open {
            None
        } else {
            let swept =
                sweep.arr.as_ref().filter(|_| sweep.inputs.iter().map(|(path, rule)| (path, *rule)).eq(shapes.iter().map(|s| (&s.path, s.rule))));
            swept.cloned().or_else(|| arrangement(shapes, DEFAULT_PRECISION).map(Arc::new))
        };
        Self {
            divided: arr.as_deref().is_some_and(own_edges_inside),
            arr,
            shapes: shapes.len(),
            lines,
            filled: std::cell::OnceCell::new(),
            touching: std::cell::OnceCell::new(),
            snap: std::cell::Cell::new(false),
            faces: std::cell::OnceCell::new(),
            known: std::cell::RefCell::default(),
        }
    }

    /// Merge faces found with Gap Detection using the same temporary bridges as Live Paint.
    /// Source indices stay those of the original inputs; bridges have no fill and are never art.
    pub fn with_gap(shapes: &[Shape], gap: f64) -> Self {
        Self::with_bridges(shapes, &crate::planar::gap_inputs(shapes, gap), &FilledSweep::default())
    }

    /// Reuse the bridges from the gap search that built these faces. `shapes` must be the
    /// same original inputs, in arrangement order, with their original keys.
    pub fn with_gap_report(shapes: &[Shape], report: &crate::GapSearchReport) -> Self {
        Self::with_sweep(shapes, report, &FilledSweep::default())
    }

    /// Builds a merger with the bridges in `report` for the original inputs. It reuses the filled sweep from
    /// [`shape_builder_with_sweep`](crate::shape_builder_with_sweep) when the paths and fill rules
    /// match in order. With open paths or bridged gaps it skips the supplied sweep and sweeps a
    /// planar map as needed. Otherwise, if the supplied sweep cannot be reused, the merger sweeps
    /// the shapes itself. Merges of shapes that cross themselves may still sweep a planar map
    /// even when they reuse the filled sweep.
    pub fn with_sweep(shapes: &[Shape], report: &crate::GapSearchReport, sweep: &FilledSweep) -> Self {
        Self::with_bridges(shapes, &crate::planar::inputs_with_gaps(shapes, &report.gaps), sweep)
    }

    /// The union of `faces`, which are faces of the shapes in their order in the stack. An edge that a
    /// raised area makes is not one of theirs: a face of [`regions_woven`] stands for all of the area
    /// that its shapes cover. [`merge_regions`] unites such faces as they are.
    pub fn merge(&self, faces: &[&Region]) -> PathData {
        self.merge_with(faces, None)
    }

    /// What is left of input `shape` when `merged` merge on their own: the union of `faces`, as
    /// [`merge`](Self::merge) gives it, except that a sliver goes in only when `shape` covers it
    /// and the merge of `merged` does not take it in.
    pub fn merge_rest(&self, shape: usize, faces: &[&Region], merged: &[&Region]) -> PathData {
        self.merge_with(faces, Some((shape, merged)))
    }

    fn merge_with(&self, faces: &[&Region], rest: Option<(usize, &[&Region])>) -> PathData {
        // `faces` are the map's when they come from `shape_builder`, and the arrangement's when
        // they come from `regions`: the one they come from gives back the area they cover.
        /// The most regions a merger keeps from one merge to the next, more than a drawing's faces.
        const MOST_KNOWN: usize = 1 << 17;
        let known = {
            let mut all = self.known.borrow_mut();
            all.keep_within(MOST_KNOWN);
            all.find_all(faces)
        };
        let size = std::cell::LazyCell::new(|| Size::of(&known, &mut self.known.borrow_mut()));
        let exact = self.exact(faces, &known, rest);
        // The slivers between the faces go in with them, which `size` leaves out.
        let slivers = exact.as_ref().map_or(0.0, |e| e.1);
        let off = |p: &PathData| size.off(p, slivers);
        let planar = || self.planar(faces, &known, rest).map(|p| (off(&p), p)).filter(|m| m.0 <= size.slack);
        let exact = exact.map(|e| e.0);
        let merged = if self.divided {
            let exact = exact.map(|p| (off(&p), p)).filter(|m| m.0 <= size.slack);
            match (planar(), exact) {
                (Some(map), Some(arr)) => Some(if arr.0 < map.0 { arr.1 } else { map.1 }),
                (map, arr) => map.or(arr).map(|m| m.1),
            }
        } else if let Some(arr) = exact {
            // A face that outlines touching at a point part from another is a face of the map alone:
            // the arrangement gives back both. A small one is within what refitting outlines can
            // change, so the map has to come out much nearer.
            let off = if self.touching() { off(&arr) } else { 0.0 };
            let map = if off > 1e-4 * size.slack { planar() } else { None };
            match map {
                Some(map) if off > size.slack || map.0 < 0.1 * off => Some(map.1),
                _ => (off <= size.slack).then_some(arr),
            }
        } else {
            planar().map(|map| map.1)
        };
        merged.filter(|p| !p.is_empty()).unwrap_or_else(|| merge_regions(faces))
    }

    /// Whether outlines of the shapes touch, so that the map can part a face of the arrangement.
    fn touching(&self) -> bool {
        *self.touching.get_or_init(|| self.lines.as_ref().is_some_and(|(shapes, _)| crate::planar::outlines_touch(shapes)))
    }

    /// `faces` merged in the planar map of the shapes, each found again by a point inside it. Two
    /// points in one face of the map show in the area of the result. `known` are the places of `faces`
    /// ([`Known::find_all`]).
    fn planar(&self, faces: &[&Region], known: &[usize], rest: Option<(usize, &[&Region])>) -> Option<PathData> {
        let past = |r: &&Region| r.sources.iter().any(|&s| s >= self.shapes);
        if faces.iter().any(past) {
            return None;
        }
        let (shapes, map) = self.lines.as_ref()?;
        // The filled regions `shape_builder` gives are faces of their own map; a gap is in the full one.
        let gap = faces.iter().chain(rest.iter().flat_map(|(_, merged)| merged.iter())).any(|r| r.sources.is_empty());
        let map = if self.arr.is_some() && !gap {
            self.filled.get_or_init(|| crate::planar::filled_map(shapes)).as_ref()?
        } else {
            map.get_or_init(|| crate::planar::map(shapes, true)).as_ref()?
        };
        let mut all = self.known.borrow_mut();
        let inside: Vec<Point> = known.iter().map(|&at| all.point(at)).collect::<Option<_>>()?;
        let rest = rest.map(|(shape, merged)| {
            // With a region that has a source past the shapes or no inside point, the merge of `merged`
            // is the union of their outlines, which leaves out the slivers between the faces.
            let points: Option<Vec<Point>> =
                if merged.iter().any(past) { None } else { all.find_all(merged).into_iter().map(|at| all.point(at)).collect() };
            crate::planar::Rest { shape, merged: points.unwrap_or_default(), cover: cover(merged, shapes.len()) }
        });
        map.merge(&inside, &cover(faces, shapes.len()), rest.as_ref())
    }

    /// `faces` merged in the arrangement, and the area of the slivers merged with them
    /// ([`Faces::slivers`]). `known` are the places of `faces` ([`Known::find_all`]).
    fn exact(&self, faces: &[&Region], known: &[usize], rest: Option<(usize, &[&Region])>) -> Option<(PathData, f64)> {
        // A gap no shape covers is no face of the arrangement: it merges in the planar map.
        if faces.iter().any(|r| r.sources.is_empty()) {
            return None;
        }
        let arr = self.arr.as_ref()?;
        let all = self.faces.get_or_init(|| Faces::new(arr));
        let mut regions = self.known.borrow_mut();
        let picked = all.pick(faces, known, self.shapes, &mut regions)?;
        let rest = rest.map(|(shape, merged)| {
            let places = regions.find_all(merged);
            // Even a gap needs an inside point for the separate merge to take slivers.
            let has_inside = places.iter().all(|&at| regions.point(at).is_some());
            let (merged, known): (Vec<_>, Vec<_>) = merged.iter().copied().zip(places).filter(|(r, _)| !r.sources.is_empty()).unzip();
            let picked = if has_inside { all.pick(&merged, &known, self.shapes, &mut regions) } else { None };
            Rest { shape, merged, picked }
        });
        let (slivers, area) = all.slivers(arr, &picked, rest.as_ref());
        all.unite(&picked, slivers, &arr.tidy, &self.snap).map(|p| (p, area))
    }
}

/// The area faces that don't overlap cover, and how far refitting their outlines can put it off.
struct Size {
    area: f64,
    slack: f64,
}

impl Size {
    /// `faces` are the places of the faces in `known`.
    fn of(faces: &[usize], known: &mut Known) -> Self {
        let sizes: Vec<(f64, f64)> = faces.iter().filter_map(|&at| known.size(at)).collect();
        let area: f64 = sizes.iter().map(|s| s.0).sum();
        let outlines: f64 = sizes.iter().map(|s| s.1).sum();
        Self { area, slack: 1e-9 * area.max(1.0) + crate::DEFAULT_PRECISION * outlines }
    }

    /// How far the area of `merged` is from it, or from it and `slivers` together if that is nearer.
    fn off(&self, merged: &PathData, slivers: f64) -> f64 {
        let more = crate::area(merged, FillRule::NonZero) - self.area;
        more.abs().min((more - slivers).abs())
    }
}

/// For each of `shapes` inputs, whether it covers one of `faces`.
pub(crate) fn cover(faces: &[&Region], shapes: usize) -> Vec<bool> {
    let mut cover = vec![false; shapes];
    for &i in faces.iter().flat_map(|r| &r.sources) {
        if let Some(c) = cover.get_mut(i) {
            *c = true;
        }
    }
    cover
}

/// For each of `slivers`, whether it shares an edge with the faces whose contours are `faces`: the
/// planar map merges those with them. One that reaches them only through another sliver would
/// leave a spike along faces that don't merge.
fn beside(faces: &BezPath, slivers: &[BezPath]) -> Vec<bool> {
    let mut beside = vec![false; slivers.len()];
    if slivers.is_empty() {
        return beside;
    }
    let Ok(eps) = eps_for(slivers.iter().chain([faces])) else { return beside };
    // How far apart the points of two faces' copies of an edge can lie, as in `unite_faces`.
    let tol = (16.0 * eps).min(DEFAULT_PRECISION);
    let cell = |p: Point| ((p.x / tol).floor() as i64, (p.y / tol).floor() as i64);
    let near = |p: Point, q: Point| p.distance(q) <= tol;
    // The edges of the slivers by the cell their start lies in, each with the index of its sliver.
    let mut edges: HashMap<(i64, i64), Vec<(CubicBez, usize)>> = HashMap::new();
    for (i, sliver) in slivers.iter().enumerate() {
        for s in sliver.segments() {
            let c = to_seg(s).c;
            // The short pieces copies of an edge can differ by are no edges.
            if [c.p1, c.p2, c.p3].iter().any(|&p| !near(p, c.p0)) {
                edges.entry(cell(c.p0)).or_default().push((c, i));
            }
        }
    }
    for s in faces.segments() {
        // The copy of the face on the other side runs back.
        let back = to_seg(s.reverse()).c;
        let (cx, cy) = cell(back.p0);
        let cells = (cx - 1..=cx + 1).flat_map(|x| (cy - 1..=cy + 1).map(move |y| (x, y)));
        for (c, i) in cells.filter_map(|k| edges.get(&k)).flatten() {
            let copies = near(c.p0, back.p0) && near(c.p1, back.p1) && near(c.p2, back.p2) && near(c.p3, back.p3);
            if copies && let Some(b) = beside.get_mut(*i) {
                *b = true;
            }
        }
    }
    beside
}

/// The union of the faces whose contours are `raw`, tidied with `tidy`. The points at one crossing
/// are welded first, as in the faces themselves. Then the points of the contours move together
/// ([`snap_points`]) when two copies of an edge in `raw` differ, which sets `snap`, or when `snap`
/// is already set. The edges two faces share go before the sweep ([`without_shared_edges`]).
fn unite_faces(raw: &BezPath, tidy: &Tidy, snap: &std::cell::Cell<bool>) -> Option<PathData> {
    let welded = tidy.welds.as_ref().and_then(|w| w.weld_path(raw));
    let raw = welded.as_ref().unwrap_or(raw);
    // The planar map joins the ends of copies of an edge within 16 eps too.
    let eps = eps_for([raw]).ok()?;
    let (snapped, differ) = snap_points(raw, 16.0 * eps);
    if differ {
        snap.set(true);
    }
    let contours = if snap.get() { &snapped } else { raw };
    let apart = without_shared_edges(contours, (16.0 * eps).min(DEFAULT_PRECISION));
    let merged = normalize_bez(apart.as_ref().unwrap_or(contours), FillRule::NonZero).ok()?;
    Some(swept_again_to_path(&merged, tidy))
}

/// `raw` without its pairs of pieces that run opposite ways between the same two points with their
/// handles within `tol` of each other, what is left of its contours joined up again. Such a pair
/// bounds nothing, but linesweeper 0.5 can leave it in where other curves run close to it at one
/// of its ends (vectorcraft#12847). The caller caps `tol` at [`DEFAULT_PRECISION`], the mean
/// width below which [`is_sliver`](crate::boolean::is_sliver) drops contours.
/// `None` when there are none, or a contour is open.
fn without_shared_edges(raw: &BezPath, tol: f64) -> Option<BezPath> {
    join_unshared(&closed_pieces(raw)?, false, tol)
}

/// The pieces of the contours in `raw`, or `None` when one of them is open.
fn closed_pieces(raw: &BezPath) -> Option<Vec<PathSeg>> {
    let raw = craft_geom::bez::explicit_moves(raw);
    let mut pieces: Vec<PathSeg> = Vec::new();
    for (range, closed) in craft_geom::bez::subpaths(&raw) {
        let contour = craft_geom::bez::segments(raw.elements().get(range)?);
        if !is_closed(&contour, closed) {
            return None;
        }
        pieces.extend(contour);
    }
    Some(pieces)
}

/// Whether a contour of `pieces` is closed, by the path (`closed`) or because it ends where it starts.
fn is_closed(pieces: &[PathSeg], closed: bool) -> bool {
    closed || pieces.first().map(PathSeg::start) == pieces.last().map(PathSeg::end)
}

/// [`without_shared_edges`] for the `pieces` of closed contours. With `always`, for contours that
/// some pairs were already left out of, the pieces are joined up when there are no more pairs too.
fn join_unshared(pieces: &[PathSeg], always: bool, tol: f64) -> Option<BezPath> {
    let ends = |s: &PathSeg| (vertex_key(s.start()), vertex_key(s.end()));
    let mut waiting: HashMap<_, Vec<usize>> = HashMap::new();
    let mut left = vec![true; pieces.len()];
    for (i, s) in pieces.iter().enumerate() {
        let back = to_seg(s.reverse()).c;
        let copies = |j: usize| pieces.get(j).map(|o| to_seg(*o).c).is_some_and(|o| o.p1.distance(back.p1) <= tol && o.p2.distance(back.p2) <= tol);
        let (from, to) = ends(s);
        let others = waiting.entry((to, from)).or_default();
        if let Some(at) = others.iter().position(|&j| copies(j)) {
            for k in [i, others.swap_remove(at)] {
                if let Some(l) = left.get_mut(k) {
                    *l = false;
                }
            }
        } else {
            waiting.entry((from, to)).or_default().push(i);
        }
    }
    if !always && left.iter().all(|l| *l) {
        return None;
    }
    // As many pieces end at each point as start there, so a walk over them ends where it started.
    let mut from: HashMap<_, Vec<usize>> = HashMap::new();
    for (i, s) in pieces.iter().enumerate().rev().filter(|(i, _)| left.get(*i) == Some(&true)) {
        from.entry(vertex_key(s.start())).or_default().push(i);
    }
    let mut out = BezPath::new();
    for (i, first) in pieces.iter().enumerate() {
        if left.get(i) != Some(&true) {
            continue;
        }
        out.move_to(first.start());
        let mut at = vertex_key(first.start());
        while let Some((j, s)) = from.get_mut(&at).and_then(Vec::pop).and_then(|j| Some((j, pieces.get(j)?))) {
            out.push(s.as_path_el());
            at = vertex_key(s.end());
            if let Some(l) = left.get_mut(j) {
                *l = false;
            }
        }
        out.close_path();
    }
    Some(out)
}

/// `raw` with the points of its contours gathered onto points more than `tol` apart: each point
/// moves onto a point kept before it within `tol`, or is kept, and the handles next to it move
/// along. A piece left within `tol` of one point is dropped. It also returns whether two copies of
/// an edge differ, before the move or after it ([`copies_differ`]).
///
/// Two faces' contours can carry the edge they share as pieces whose ends lie a few eps apart, the
/// difference left as pieces shorter than eps: linesweeper 0.5 rebuilds a contour's run of pieces
/// of one input curve from that curve and does not move the rebuilt ends onto the sweep's points.
/// Uniting the faces as they are can leave the space between the two copies in, as a hairline that
/// reaches a hole through those short pieces (a spur) or as a seam that splits the outline (#1770).
/// Copies that share their ends leave at most a hairline contour of their own, which
/// [`is_sliver`](crate::boolean::is_sliver) drops.
fn snap_points(raw: &BezPath, tol: f64) -> (BezPath, bool) {
    let raw = craft_geom::bez::explicit_moves(raw);
    let found = craft_geom::bez::subpaths(&raw);
    let contours = found.iter().filter_map(|(range, _)| raw.elements().get(range.clone())).map(craft_geom::bez::segments);
    let (contours, kept) = snap_pieces(contours, tol);
    let mut out = BezPath::new();
    for (pieces, (_, closed)) in contours.iter().zip(&found) {
        if let Some((first, ..)) = pieces.first() {
            out.move_to(first.start());
            pieces.iter().for_each(|(piece, ..)| out.push(piece.as_path_el()));
            if *closed {
                out.close_path();
            }
        }
    }
    let differ = copies_differ(&contours, kept, &HashSet::new(), tol);
    (out, differ)
}

/// A piece of a contour after [`snap_pieces`] moved its ends, the segment it was before, and the
/// indices of the two points it runs between.
type Snapped = (PathSeg, PathSeg, [usize; 2]);

/// The pieces of each of `contours` with their ends gathered as [`snap_points`] says, and the
/// number of points kept.
fn snap_pieces(contours: impl Iterator<Item = Vec<PathSeg>>, tol: f64) -> (Vec<Vec<Snapped>>, usize) {
    let cell = |p: Point| ((p.x / tol).floor() as i64, (p.y / tol).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<(usize, Point)>> = HashMap::new();
    let mut snapped: HashMap<(u64, u64), (usize, Point)> = HashMap::new();
    let mut kept: usize = 0;
    let mut snap = |p: Point| {
        *snapped.entry(vertex_key(p)).or_insert_with(|| {
            let (cx, cy) = cell(p);
            let near = (cx - 1..=cx + 1)
                .flat_map(|x| (cy - 1..=cy + 1).map(move |y| (x, y)))
                .filter_map(|k| grid.get(&k))
                .flatten()
                .find(|(_, q)| q.distance(p) <= tol)
                .copied();
            near.unwrap_or_else(|| {
                let v = (kept, p);
                kept += 1;
                grid.entry((cx, cy)).or_default().push(v);
                v
            })
        })
    };
    let mut out: Vec<Vec<Snapped>> = Vec::new();
    for contour in contours {
        let mut pieces = Vec::new();
        for s in contour {
            let ((i, a), (j, b)) = (snap(s.start()), snap(s.end()));
            let mut seg = to_seg(s);
            crate::planar::pin_ends(std::slice::from_mut(&mut seg), a, b);
            if a == b && seg.c.p1.distance(a) <= tol && seg.c.p2.distance(a) <= tol {
                continue;
            }
            let piece = if (a, b) == (s.start(), s.end()) {
                s
            } else if seg.line {
                PathSeg::Line(Line::new(a, b))
            } else {
                PathSeg::Cubic(seg.c)
            };
            pieces.push((piece, s, [i, j]));
        }
        out.push(pieces);
    }
    (out, kept)
}

/// Whether two copies of an edge in `contours` differ. Each piece comes with the segment it was
/// before the move and the indices of the two points it runs between, out of `points`. A copy is a
/// chain of pieces between junctions, the points where other than two piece ends meet. Two chains
/// that run opposite ways between the same two junctions, with the middle and the end of each
/// piece within `tol` of the other chain, are copies of one edge, and they differ when one is not
/// the exact reverse of the other, after the move or before it. The points in `joined`
/// ([`vertex_key`]) are junctions where pieces that `contours` leaves out end.
fn copies_differ(contours: &[Vec<Snapped>], points: usize, joined: &HashSet<(u64, u64)>, tol: f64) -> bool {
    let mut degree = vec![0usize; points];
    for &v in contours.iter().flatten().flat_map(|(_, _, ends)| ends) {
        if let Some(d) = degree.get_mut(v) {
            *d += 1;
        }
    }
    let mut left_out = vec![false; points];
    if !joined.is_empty() {
        for (_, was, [a, b]) in contours.iter().flatten() {
            for (v, p) in [(*a, was.start()), (*b, was.end())] {
                if let Some(l) = left_out.get_mut(v) {
                    *l |= joined.contains(&vertex_key(p));
                }
            }
        }
    }
    let junction = |v: usize| degree.get(v) != Some(&2) || left_out.get(v) == Some(&true);
    // (pieces, the segments they were, first point, last point). A contour through no junction
    // shares no point with another contour.
    let mut chains: Vec<(Vec<PathSeg>, Vec<PathSeg>, usize, usize)> = Vec::new();
    for pieces in contours {
        let Some(first) = pieces.iter().position(|(_, _, [a, _])| junction(*a)) else { continue };
        let (mut cur, mut was): (Vec<PathSeg>, Vec<PathSeg>) = (Vec::new(), Vec::new());
        let (mut from, mut to) = (0, 0);
        for &(s, w, [a, b]) in pieces.iter().cycle().skip(first).take(pieces.len()) {
            if junction(a) && !cur.is_empty() {
                chains.push((std::mem::take(&mut cur), std::mem::take(&mut was), from, to));
            }
            if cur.is_empty() {
                from = a;
            }
            cur.push(s);
            was.push(w);
            to = b;
        }
        chains.push((cur, was, from, to));
    }
    let key = |a: usize, b: usize| (a.min(b), a.max(b));
    let mut by_ends: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (k, (_, _, a, b)) in chains.iter().enumerate() {
        by_ends.entry(key(*a, *b)).or_default().push(k);
    }
    let reversed = |a: &[PathSeg], b: &[PathSeg]| a.iter().rev().map(|s| s.reverse()).eq(b.iter().copied());
    let mut paired = vec![false; chains.len()];
    for (k, (segs, was, a, b)) in chains.iter().enumerate() {
        if paired.get(k) != Some(&false) {
            continue;
        }
        let Some(candidates) = by_ends.get(&key(*a, *b)) else { continue };
        let found = candidates.iter().filter(|&&j| j > k && paired.get(j) == Some(&false)).find_map(|&j| {
            let (other, other_was, c, d) = chains.get(j)?;
            (c == b && d == a && along(segs, other, tol)).then_some((j, other, other_was))
        });
        let Some((j, other, other_was)) = found else { continue };
        for i in [k, j] {
            if let Some(p) = paired.get_mut(i) {
                *p = true;
            }
        }
        if !reversed(segs, other) || !reversed(was, other_was) {
            return true;
        }
    }
    false
}

/// Whether the middle and the end of every piece of `a` lie within `tol` of `b`, and the middle
/// and the end of every piece of `b` lie within `tol` of `a`. `a` and `b` run opposite ways.
fn along(a: &[PathSeg], b: &[PathSeg], tol: f64) -> bool {
    let covers = |from: &[PathSeg], to: &[PathSeg]| {
        // Each point's search goes back along `to` from the piece the point before it was near.
        let mut at = to.len();
        from.iter().flat_map(|s| [s.eval(0.5), s.end()]).all(|p| {
            let mut order = to.iter().enumerate().take(at).rev().chain(to.iter().enumerate().skip(at).rev());
            let Some((i, _)) = order.find(|(_, t)| t.nearest(p, 1e-12).distance_sq.sqrt() <= tol) else { return false };
            at = i + 1;
            true
        })
    };
    covers(a, b) && covers(b, a)
}

/// [`along`] with each piece checked at points no farther apart along its control polygon than
/// `tol`, at most 64 to a piece, so curves that meet at the middles and ends of their pieces but
/// part between them are not one. `a` and `b` run opposite ways. Each piece's samples include its
/// middle. Chains whose pieces pair up with control points within `tol` of each other are one
/// without sampling: each point of such a piece is within `tol` of the point of its pair at the same
/// parameter.
fn along_closely(a: &[PathSeg], b: &[PathSeg], tol: f64) -> bool {
    let within = |p: Point, q: Point| p.distance(q) <= tol;
    let paired = a.len() == b.len()
        && a.iter().zip(b.iter().rev()).all(|(p, q)| match (p, q.reverse()) {
            (PathSeg::Line(x), PathSeg::Line(y)) => within(x.p0, y.p0) && within(x.p1, y.p1),
            (PathSeg::Quad(x), PathSeg::Quad(y)) => within(x.p0, y.p0) && within(x.p1, y.p1) && within(x.p2, y.p2),
            (PathSeg::Cubic(x), PathSeg::Cubic(y)) => within(x.p0, y.p0) && within(x.p1, y.p1) && within(x.p2, y.p2) && within(x.p3, y.p3),
            _ => false,
        });
    if paired {
        return true;
    }
    let samples = |s: &PathSeg| {
        let len = match s {
            PathSeg::Line(l) => l.p0.distance(l.p1),
            PathSeg::Quad(q) => q.p0.distance(q.p1) + q.p1.distance(q.p2),
            PathSeg::Cubic(c) => c.p0.distance(c.p1) + c.p1.distance(c.p2) + c.p2.distance(c.p3),
        };
        // An even count puts a sample at the middle of the piece.
        let n = if tol > 0.0 { ((len / tol / 2.0).ceil().clamp(1.0, 32.0) as usize) * 2 } else { 64 };
        let s = *s;
        (1..=n).map(move |k| s.eval(k as f64 / n as f64))
    };
    let covers = |from: &[PathSeg], to: &[PathSeg]| {
        // Each point's search goes back along `to` from the piece the point before it was near.
        let mut at = to.len();
        from.iter().flat_map(samples).all(|p| {
            let mut order = to.iter().enumerate().take(at).rev().chain(to.iter().enumerate().skip(at).rev());
            let Some((i, _)) = order.find(|(_, t)| t.nearest(p, 1e-12).distance_sq.sqrt() <= tol) else { return false };
            at = i + 1;
            true
        })
    };
    covers(a, b) && covers(b, a)
}

/// Pathfinder Outline: split every shape's boundary at junctions of the arrangement. Junctions
/// closer together than `reach` are one, and coincident edges within ten times it are one edge.
/// `reach` is the larger of the arrangement's tolerance for the art's size and `precision` / 10,000,
/// with `precision` kept within 0.001 to 10 pt (Pathfinder Options › Precision's range), so the
/// default precision gives 0.000001 pt as before. Scaling the art and the precision together scales
/// `reach` by the same amount.
fn outline_edges(arr: &Arrangement, shapes: &[Shape], precision: f64) -> Vec<Shape> {
    // Sorted by x (then y), so a segment needs only the junctions inside its control box.
    let junctions = arr.junctions();
    let slack = arr.slack();
    // Measured on the fills: handles past the ends of an open path are no part of the art.
    let bounds = |s: &Shape| if s.path.is_closed() { s.path.control_bounds() } else { Some(fill_bezpath(&s.path).control_box()) };
    let scale = shapes.iter().filter_map(bounds).map(|r| r.width().max(r.height())).fold(1.0, f64::max);
    let tol = scale * 1e-7;
    let reach = tol.max(1e-6 * (precision / DEFAULT_PRECISION).clamp(0.1, 1000.0));
    // (chain, key, source index)
    let mut chains: Vec<(Vec<Seg>, u64)> = Vec::new();
    for s in shapes {
        for sp in &s.path.subpaths {
            if sp.anchors.len() < 2 {
                continue;
            }
            let sp = sp.closed_for_fill();
            // Split each segment at junctions; record which piece starts are breaks.
            let mut pieces: Vec<(Seg, bool)> = Vec::new();
            for i in 0..sp.segment_count() {
                let c = sp.segment(i);
                let line = sp.segment_is_line(i);
                // The ordinary line test also accepts very short handles. They must still
                // participate in the cubic check, as they did before.
                let exact_line = c.p0 == c.p1 && c.p2 == c.p3 && c.p0.is_finite() && c.p3.is_finite();
                // A point within `reach` of the curve is within `reach` of its control box (the
                // curve stays inside its control points' hull), so the other junctions can't match.
                let bounds = if exact_line {
                    kurbo::Rect::from_points(c.p0, c.p3)
                } else {
                    kurbo::Shape::bounding_box(&c).union(kurbo::Rect::from_points(c.p1, c.p2))
                };
                let b = bounds.inflate(reach, reach);
                let lo = junctions.partition_point(|(j, _)| j.x < b.x0);
                let mut ts: Vec<(f64, Point)> = junctions
                    .get(lo..)
                    .unwrap_or_default()
                    .iter()
                    .take_while(|(j, _)| j.x <= b.x1)
                    .filter(|(j, _)| j.y >= b.y0 && j.y <= b.y1)
                    .filter_map(|&(swept, j)| {
                        // At a straight edge's own endpoint, its parameter is already known.
                        // Interior junctions keep the same cubic parameter and resulting coordinates.
                        if exact_line {
                            if j == c.p0 {
                                return Some((0.0, j));
                            }
                            if j == c.p3 {
                                return Some((1.0, j));
                            }
                        }
                        // The place on a straight edge can be further from a curve than the
                        // sweep's own point is.
                        let nr = c.nearest(swept, 1e-9);
                        (nr.distance_sq.sqrt() <= reach).then_some((nr.t, j))
                    })
                    .collect();
                ts.sort_by(|a, b| a.0.total_cmp(&b.0));
                // Junctions are compared where they are, not by parameter: a shape's own anchor and
                // a crossing computed a hair from it are one junction, and one within `reach` of an
                // end of the segment is that end. Else a sliver piece is left between them (#3870).
                let at = |t: f64| kurbo::ParamCurve::eval(&c, t);
                let start_is_junction = ts.first().is_some_and(|&(t, _)| at(t).distance(c.p0) <= reach);
                let mut cuts: Vec<(f64, Point)> = vec![(0.0, c.p0)];
                for (t, j) in ts {
                    let p = at(t);
                    let last = at(cuts.last().map_or(0.0, |c| c.0));
                    if p.distance(last) > reach && p.distance(c.p3) > reach {
                        // The pieces of every path cut here end on the one junction. A junction
                        // beside a straight segment, or further from a curve than the sweep moves
                        // points, is not on this path.
                        let meets = j.distance(p) <= slack && (!line || crate::straight::is_on_line(j, c.p0, c.p3));
                        cuts.push((t, if meets { j } else { sp.segment_point(i, t) }));
                    }
                }
                cuts.push((1.0, c.p3));
                for (k, w) in cuts.windows(2).enumerate() {
                    let ((from, a), (to, b)) = (w[0], w[1]);
                    let mut seg = [Seg { c: crate::addons::pathtools::part(&c, from, to), line: false }];
                    crate::planar::pin_ends(&mut seg, a, b);
                    let [seg] = seg;
                    let seg = if line { Seg::line(a, b) } else { seg };
                    pieces.push((seg, if k == 0 { start_is_junction } else { true }));
                }
            }
            // Chain pieces between breaks.
            let first_break = pieces.iter().position(|(_, b)| *b);
            match first_break {
                None => {
                    let segs: Vec<Seg> = pieces.into_iter().map(|(s, _)| s).collect();
                    chains.push((segs, s.key));
                }
                Some(k) => {
                    pieces.rotate_left(k);
                    let mut cur: Vec<Seg> = Vec::new();
                    for (seg, brk) in pieces {
                        if brk && !cur.is_empty() {
                            chains.push((std::mem::take(&mut cur), s.key));
                        }
                        cur.push(seg);
                    }
                    if !cur.is_empty() {
                        chains.push((cur, s.key));
                    }
                }
            }
        }
    }
    // De-duplicate coincident chains, keeping the front-most key (later shapes overwrite). A
    // match has its midpoint within `near` of this one's, so only the chains in the grid cells
    // around it are candidates; the first of them in `out` order is the one a scan would find.
    // Ends and midpoint only pick the candidates: two chains are one edge when each lies within `d`
    // of the other along its whole length.
    let mut out: Vec<(Vec<Seg>, u64)> = Vec::new();
    let mut sigs: Vec<(Point, Point, Point)> = Vec::new();
    let mut paths: Vec<Vec<PathSeg>> = Vec::new();
    let as_path = |c: &[Seg]| -> Vec<PathSeg> {
        c.iter().map(|s| if s.line { PathSeg::Line(Line::new(s.c.p0, s.c.p3)) } else { PathSeg::Cubic(s.c) }).collect()
    };
    let reversed = |c: &[PathSeg]| -> Vec<PathSeg> { c.iter().rev().map(|s| s.reverse()).collect() };
    let sig = |c: &[Seg]| -> (Point, Point, Point) {
        let a = c[0].c.p0;
        let b = c[c.len() - 1].c.p3;
        let mid = mid_point(c);
        (a, b, mid)
    };
    let d = reach * 10.0;
    let near = |p: Point, q: Point| p.distance(q) <= d;
    let cell = |p: Point| ((p.x / d).floor() as i64, (p.y / d).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (chain, key) in chains {
        let (a, b, m) = sig(&chain);
        let path = as_path(&chain);
        let (cx, cy) = cell(m);
        let found = (cx - 1..=cx + 1)
            .flat_map(|x| (cy - 1..=cy + 1).map(move |y| (x, y)))
            .filter_map(|k| grid.get(&k))
            .flatten()
            .copied()
            .filter(|&i| {
                let (a2, b2, m2) = sigs[i];
                let other = &paths[i];
                let same = near(a, a2) && near(b, b2);
                let opposite = near(a, b2) && near(b, a2);
                if !near(m, m2) || !(same || opposite) {
                    return false;
                }
                // A chain whose ends meet matches both ways round; the end of its first piece shows
                // which way the other runs. `along_closely` takes chains that run opposite ways.
                let runs_same = same
                    && (!opposite
                        || match (path.first(), other.first(), other.last()) {
                            (Some(p), Some(f), Some(l)) => p.end().distance(f.end()) <= p.end().distance(l.start()),
                            _ => true,
                        });
                if runs_same { along_closely(&path, &reversed(other), d) } else { along_closely(&path, other, d) }
            })
            .min();
        match found {
            Some(i) => out[i].1 = key,
            None => {
                grid.entry((cx, cy)).or_default().push(out.len());
                sigs.push((a, b, m));
                paths.push(path);
                out.push((chain, key));
            }
        }
    }
    out.into_iter()
        .filter_map(|(chain, key)| {
            // Chain joints are the shapes' own anchors, so there is nothing to re-merge.
            let sp = segs_to_subpath(&chain, false)?;
            Some(Shape::new(PathData::single(sp), FillRule::NonZero, key))
        })
        .collect()
}

fn mid_point(c: &[Seg]) -> Point {
    let lens: Vec<f64> = c.iter().map(|s| kurbo::ParamCurveArclen::arclen(&s.c, 1e-6)).collect();
    let total: f64 = lens.iter().sum();
    let mut acc = 0.0;
    for (s, l) in c.iter().zip(&lens) {
        if acc + l >= total / 2.0 && *l > 0.0 {
            let t = crate::addons::pathtools::inv_arclen(&s.c, total / 2.0 - acc, *l);
            return s.c.eval(t);
        }
        acc += l;
    }
    c[0].c.p0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::{CONTOUR_PASSES, COVERS_LISTED};
    use craft_geom::{Rect, SubPath, shapes};
    use proptest::prelude::*;

    /// The faces one contour pass per mask finds: what [`regions_of`] must match exactly when no
    /// face lies inside a hole of its own mask (`grouped` puts such an island in the frame's face).
    fn regions_one_mask_at_a_time(arr: &Arrangement) -> Vec<Region> {
        let mut out = Vec::new();
        for mask in flag_masks(arr) {
            let c = arr.contours(|m| m == mask.as_slice()).unwrap();
            let sources: Vec<usize> = mask.iter().enumerate().filter(|(_, b)| **b).map(|(i, _)| i).collect();
            for g in c.grouped() {
                let path = contours_to_path(&c, g, &arr.tidy);
                if !path.is_empty() {
                    out.push(Region { path, sources: sources.clone() });
                }
            }
        }
        out
    }

    /// The distinct non-empty coverages next to some edge as a flag per input, sorted.
    fn flag_masks(arr: &Arrangement) -> Vec<Vec<bool>> {
        let mut set = std::collections::BTreeSet::new();
        for s in arr.top.segment_indices() {
            let h = s.first_half();
            for w in [arr.top.winding_clockwise(h), arr.top.winding_counter_clockwise(h)] {
                let m = arr.mask(w);
                if m.iter().any(|&b| b) {
                    set.insert(m);
                }
            }
        }
        set.into_iter().collect()
    }

    /// [`coverages`] lists the inputs of each of [`flag_masks`] in its order, and [`regions_of`] finds the faces one contour pass per flag mask finds, in the same order.
    fn same_as_one_mask_at_a_time(shapes: &[Shape]) {
        let arr = arrangement(shapes, DEFAULT_PRECISION).expect("arrangement");
        let listed: Vec<Vec<usize>> = flag_masks(&arr).iter().map(|m| m.iter().enumerate().filter(|(_, b)| **b).map(|(i, _)| i).collect()).collect();
        let (masks, sides) = coverages(&arr);
        assert_eq!(masks, listed);
        for s in arr.top.segment_indices() {
            for h in [s.first_half(), s.second_half()] {
                let covered: Vec<usize> = arr.covered(arr.top.winding_clockwise(h)).collect();
                assert_eq!(sides[h].map_or(&[][..], |i| &masks[i]), covered);
            }
        }
        assert_eq!(regions_of(&arr), regions_one_mask_at_a_time(&arr));
    }

    /// A stack of squares, each inside the last, makes a mask for every edge as long as the stack is high there: the
    /// masks held are bounded, and past the bound no faces are listed, instead of a list of the square of the stack.
    #[test]
    fn distinct_masks_stop_at_their_limits() {
        let n = 200usize;
        let stack: Vec<Shape> =
            (0..n).map(|k| Shape::new(rect(k as f64, k as f64, 1000.0 - k as f64, 1000.0 - k as f64), FillRule::NonZero, k as u64)).collect();
        let arr = arrangement(&stack, DEFAULT_PRECISION).expect("arrangement");
        let masks = |max_work, max_entries| coverages_within(&arr, max_work, max_entries).map(|(masks, _)| masks.len());
        assert_eq!(masks(MAX_MASK_WORK, MAX_MASK_ENTRIES), Some(n));
        // The masks hold 1 + 2 + .. + n indices.
        let held = n * (n + 1) / 2;
        assert_eq!(masks(usize::MAX, held), Some(n));
        assert_eq!(masks(usize::MAX, held - 1), None);
        assert_eq!(masks(10, usize::MAX), None);
    }

    #[test]
    fn capped_regions_keep_the_successful_contours_and_their_sweep() {
        use crate::boolean::with_failing_passes;
        let shapes = [0.0, 20.0].map(|x| Shape::new(rect(x, 0.0, x + 10.0, 10.0), FillRule::NonZero, 1));
        let all = regions(&shapes);
        let mut sweep = FilledSweep::default();
        // The two disjoint squares share a batch. Fail the batch and its first half.
        let partial = with_failing_passes(0..2, || regions_capped_with_sweep(&shapes, DEFAULT_PRECISION, usize::MAX, Some(&mut sweep)));
        let (faces, outcome) = partial.unwrap();
        assert_eq!(outcome, Err(PathOpsError::Degenerate));
        assert_eq!(faces.len(), 1);
        assert!(all.contains(&faces[0]) && sweep.arr.is_some());
        let mut sweep = FilledSweep::default();
        assert!(with_failing_passes(0..2, || undivided_regions(&shapes, DEFAULT_PRECISION, usize::MAX, Some(&mut sweep))).is_none());
        assert!(sweep.arr.is_some());
        assert!(regions_capped(&shapes, DEFAULT_PRECISION, 0).is_none());
        let mut twice = shapes[0].path.clone();
        twice.subpaths.extend_from_within(..);
        let empty = [Shape::new(twice, FillRule::EvenOdd, 0)];
        assert_eq!(regions_capped(&empty, DEFAULT_PRECISION, usize::MAX), Some((Vec::new(), Ok(()))));
    }

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> PathData {
        shapes::rectangle(Rect::new(x0, y0, x1, y1))
    }

    /// Pathfinder Options › Precision: pieces thinner than the precision are dropped, so a 0.5 pt
    /// strip that the default keeps goes at a precision of 1 pt, whether the Pathfinder works on
    /// the arrangement (Divide), the planar map (Divide with an open path) or the union (Unite).
    #[test]
    fn precision_drops_pieces_thinner_than_it() {
        let overlapping =
            [Shape::new(rect(0.0, 0.0, 100.0, 100.0), FillRule::NonZero, 1), Shape::new(rect(0.0, 99.5, 100.0, 200.0), FillRule::NonZero, 2)];
        let line = PathData::single(SubPath::polyline(&[Point::new(-10.0, 99.5), Point::new(110.0, 99.5)], false));
        let cut = [Shape::new(rect(0.0, 0.0, 100.0, 100.0), FillRule::NonZero, 1), Shape::new(line, FillRule::NonZero, 2)];
        let apart =
            [Shape::new(rect(0.0, 0.0, 100.0, 100.0), FillRule::NonZero, 1), Shape::new(rect(0.0, 150.0, 100.0, 150.5), FillRule::NonZero, 2)];
        for (what, op, shapes, kept) in [
            ("Divide", PathfinderOp::Divide, &overlapping, 3),
            ("Divide with an open path", PathfinderOp::Divide, &cut, 2),
            ("Unite", PathfinderOp::Unite, &apart, 2),
        ] {
            let count = |r: Vec<Shape>| r.iter().map(|s| s.path.subpaths.len()).sum::<usize>();
            assert_eq!(pathfinder_with(op, shapes, DEFAULT_PRECISION), pathfinder(op, shapes), "{what}: the default is the plain Pathfinder");
            assert_eq!(count(pathfinder(op, shapes)), kept, "{what}: the default keeps the strip");
            assert_eq!(count(pathfinder_with(op, shapes, 1.0)), kept - 1, "{what}: 1 pt drops it");
            assert_eq!(pathfinder_with(op, shapes, f64::NAN), pathfinder(op, shapes), "{what}: an invalid precision is the default");
        }
    }

    /// The planar map that Divide with an open path uses merges two edges between the same points
    /// only when they are closer than the precision: a lens 0.005 pt thick between two curves is a
    /// piece at a precision of 0.001 pt, and not at the default.
    #[test]
    fn open_path_divide_keeps_a_lens_thicker_than_the_precision() {
        // Curves monotonic in x and y, so the sweep keeps each one whole between the shared ends;
        // their middles are 0.005 pt apart.
        let shift = 0.005 / 0.75 / std::f64::consts::SQRT_2;
        let curve = |d: f64| [Point::new(0.0, 0.0), Point::new(d, 50.0 - d), Point::new(50.0 + d, 100.0 - d), Point::new(100.0, 100.0)];
        let (top, bottom) = (curve(0.0), curve(shift));
        let mut bp = kurbo::BezPath::new();
        bp.move_to(top[0]);
        bp.curve_to(top[1], top[2], top[3]);
        bp.curve_to(bottom[2], bottom[1], bottom[0]);
        bp.close_path();
        let lens = Shape::new(PathData::from_bezpath(&bp), FillRule::NonZero, 1);
        let line = PathData::single(SubPath::polyline(&[Point::new(200.0, 0.0), Point::new(300.0, 0.0)], false));
        let shapes = [lens, Shape::new(line, FillRule::NonZero, 2)];
        let area = |r: &[Shape]| r.iter().map(|s| crate::area(&s.path, FillRule::NonZero)).sum::<f64>();
        let fine = pathfinder_with(PathfinderOp::Divide, &shapes, 0.001);
        assert!(area(&fine) > 0.1, "the lens is a piece: {} pt²", area(&fine));
        assert_eq!(area(&pathfinder(PathfinderOp::Divide, &shapes)), 0.0, "thinner than the default precision");
    }

    /// Shapes on a coarse grid, so that edges and corners coincide: rectangles, rectangles with
    /// a hole, ellipses and polygons that may cross themselves, under either fill rule.
    fn arb_shape() -> impl Strategy<Value = Shape> {
        let c = || (0..12i32).prop_map(|v| f64::from(v) * 10.0);
        let r = (c(), c(), 1..6i32, 1..6i32).prop_map(|(x, y, w, h)| (x, y, x + f64::from(w) * 10.0, y + f64::from(h) * 10.0));
        let path = prop_oneof![
            r.clone().prop_map(|(x0, y0, x1, y1)| rect(x0, y0, x1, y1)),
            r.clone().prop_map(|(x0, y0, x1, y1)| {
                let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
                let mut p = rect(x0 - 10.0, y0 - 10.0, x1 + 10.0, y1 + 10.0);
                p.subpaths.extend(rect(x0, y0, cx.max(x0 + 5.0), cy.max(y0 + 5.0)).subpaths);
                p
            }),
            r.prop_map(|(x0, y0, x1, y1)| shapes::ellipse(Rect::new(x0, y0, x1, y1))),
            prop::collection::vec((c(), c()), 3..7).prop_map(|pts| {
                let pts: Vec<Point> = pts.into_iter().map(|(x, y)| Point::new(x, y)).collect();
                PathData::single(SubPath::polyline(&pts, true))
            }),
        ];
        (path, any::<bool>(), any::<u64>())
            .prop_map(|(p, even_odd, key)| Shape::new(p, if even_odd { FillRule::EvenOdd } else { FillRule::NonZero }, key))
    }

    /// Contours that touch at a point, which the sweep's tree of contours gets wrong
    /// ([`face_groups`]): each face keeps its holes, and no hole is a face of its own.
    #[test]
    fn contours_touching_at_a_point_keep_their_faces() {
        let sorted = |shapes: &[Shape]| {
            let mut v: Vec<(Vec<usize>, f64)> =
                regions(shapes).iter().map(|r| (r.sources.clone(), crate::area(&r.path, FillRule::NonZero))).collect();
            v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
            v
        };
        // A frame whose cutout corner (60,110) touches its hole: the sweep makes the frame an
        // island inside the hole.
        let mut frame = rect(50.0, 100.0, 80.0, 130.0);
        frame.subpaths.extend(rect(60.0, 110.0, 65.0, 115.0).subpaths);
        let s = [Shape::new(rect(20.0, 70.0, 60.0, 110.0), FillRule::NonZero, 0), Shape::new(frame, FillRule::EvenOdd, 0)];
        assert_eq!(sorted(&s), [(vec![0], 1500.0), (vec![0, 1], 100.0), (vec![1], 775.0)]);
        // Two holes touching at (30,50): the sweep makes the second an island inside the first.
        let s = [
            Shape::new(rect(0.0, 0.0, 100.0, 100.0), FillRule::NonZero, 0),
            Shape::new(rect(20.0, 40.0, 30.0, 50.0), FillRule::NonZero, 0),
            Shape::new(rect(30.0, 50.0, 40.0, 60.0), FillRule::NonZero, 0),
        ];
        assert_eq!(sorted(&s), [(vec![0], 9800.0), (vec![0, 1], 100.0), (vec![0, 2], 100.0)]);
    }

    #[test]
    fn crossing_strips_match_one_mask_at_a_time() {
        let mut v = Vec::new();
        for i in 0..12 {
            let x = 10.0 + 20.0 * f64::from(i);
            v.push(Shape::new(rect(x, 0.0, x + 4.0, 250.0), FillRule::NonZero, 1));
            v.push(Shape::new(rect(0.0, x, 250.0, x + 4.0), FillRule::NonZero, 2));
        }
        same_as_one_mask_at_a_time(&v);
        // Every crossing, and each strip in 13 pieces.
        assert_eq!(regions(&v).len(), 12 * 12 + 2 * 12 * 13);
    }

    /// The coverages come in the order of their flag masks, with the same regions, for shapes that
    /// overlap, nest, touch or lie apart, and for more than 64 shapes stacked out of their order
    /// across the page.
    #[test]
    fn coverages_keep_the_order_of_their_flag_masks() {
        let r = |x0: f64, y0: f64, x1: f64, y1: f64| Shape::new(rect(x0, y0, x1, y1), FillRule::NonZero, 1);
        let overlapping = vec![r(0.0, 0.0, 100.0, 100.0), r(50.0, 50.0, 150.0, 150.0), r(25.0, 75.0, 125.0, 175.0)];
        let nested = vec![r(0.0, 0.0, 300.0, 300.0), r(50.0, 50.0, 250.0, 250.0), r(100.0, 100.0, 200.0, 200.0), r(140.0, 140.0, 160.0, 160.0)];
        let touching = vec![r(0.0, 0.0, 100.0, 100.0), r(100.0, 0.0, 200.0, 100.0), r(0.0, 100.0, 100.0, 200.0), r(100.0, 100.0, 200.0, 200.0)];
        let apart = vec![r(0.0, 0.0, 10.0, 10.0), r(50.0, 0.0, 60.0, 10.0), r(0.0, 50.0, 10.0, 60.0)];
        // 70 strips, each overlapping its neighbors, stacked in an order other than across the
        // page, and two bars across them.
        let mut many: Vec<Shape> = (0..70)
            .map(|i| {
                let x = 10.0 * f64::from((i * 37) % 70);
                r(x, 0.0, x + 15.0, 300.0)
            })
            .collect();
        many.insert(20, r(-10.0, 100.0, 730.0, 110.0));
        many.push(r(-10.0, 200.0, 730.0, 205.0));
        for (what, shapes) in [("overlapping", overlapping), ("nested", nested), ("touching", touching), ("apart", apart), ("many", many)] {
            assert!(!regions(&shapes).is_empty(), "{what}");
            same_as_one_mask_at_a_time(&shapes);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, rng_seed: proptest::test_runner::RngSeed::Fixed(0x5eed_9a7f), ..ProptestConfig::default() })]

        /// Batching the masks changes nothing: the same regions, in the same order, with the same
        /// contours in each.
        #[test]
        fn batched_regions_match_one_mask_at_a_time(v in prop::collection::vec(arb_shape(), 1..8)) {
            same_as_one_mask_at_a_time(&v);
        }
    }

    /// The edge that the two faces of the #1770 tests share.
    fn shared_edge() -> kurbo::CubicBez {
        kurbo::CubicBez::new((100.0, 0.0), (130.0, 30.0), (130.0, 70.0), (100.0, 100.0))
    }

    /// Two faces on either side of [`shared_edge`]. The right face's copy of the edge has its ends
    /// moved along the bottom and top edges by `bottom` and `top`, its handles moved with them, and
    /// its first handle moved by `nudge` more.
    fn faces_apart(bottom: f64, top: f64, nudge: f64) -> BezPath {
        use kurbo::{CubicBez, Vec2};
        let edge = shared_edge();
        let (p0, p3) = (edge.p0 + Vec2::new(bottom, 0.0), edge.p3 + Vec2::new(top, 0.0));
        let copy = CubicBez::new(p0, edge.p1 + (p0 - edge.p0) + Vec2::new(0.0, nudge), edge.p2 + (p3 - edge.p3), p3);
        let mut raw = BezPath::new();
        raw.move_to((0.0, 0.0));
        raw.line_to(edge.p0);
        raw.curve_to(edge.p1, edge.p2, edge.p3);
        raw.line_to((0.0, 100.0));
        raw.close_path();
        raw.move_to(copy.p0);
        raw.line_to((200.0, 0.0));
        raw.line_to((200.0, 100.0));
        raw.line_to(copy.p3);
        raw.curve_to(copy.p2, copy.p1, copy.p0);
        raw.close_path();
        raw
    }

    /// Two faces whose copies of [`shared_edge`] are exact reverses of each other. The left face
    /// has a point 5e-6 pt from another point.
    fn faces_matching() -> BezPath {
        let edge = shared_edge();
        let mut raw = BezPath::new();
        raw.move_to((0.0, 0.0));
        raw.line_to(edge.p0);
        raw.curve_to(edge.p1, edge.p2, edge.p3);
        raw.line_to((0.0, 100.0));
        raw.curve_to((-20.0, 90.0), (-30.0, 70.0), (-30.0, 50.0));
        raw.line_to((-30.0, 50.0 - 5e-6));
        raw.curve_to((-20.0, 40.0), (-20.0, 10.0), (0.0, 0.0));
        raw.close_path();
        raw.move_to(edge.p0);
        raw.line_to((200.0, 0.0));
        raw.line_to((200.0, 100.0));
        raw.line_to(edge.p3);
        raw.curve_to(edge.p2, edge.p1, edge.p0);
        raw.close_path();
        raw
    }

    /// #1770: two faces' contours carry the edge they share as copies whose ends lie a few eps
    /// apart, at one end or at both, with or without a handle a rounding error apart. The faces
    /// unite into one outline, with no hairline left between the copies.
    #[test]
    fn faces_unite_into_one_outline_when_their_copies_of_an_edge_end_a_few_eps_apart() {
        let tidy = Tidy::free(crate::DEFAULT_PRECISION);
        for (bottom, top, nudge) in [(0.0, 3e-6, 4e-7), (3e-6, 3e-6, 4e-7), (0.0, 3e-6, 0.0), (3e-6, 3e-6, 0.0)] {
            let merged = unite_faces(&faces_apart(bottom, top, nudge), &tidy, &std::cell::Cell::new(false)).unwrap();
            assert_eq!(merged.subpaths.len(), 1, "ends apart by {bottom} and {top}, nudge {nudge}: {merged:?}");
            assert!((merged.length() - 600.0).abs() < 1e-3, "ends apart by {bottom} and {top}, nudge {nudge}: {} pt of outline", merged.length());
        }
    }

    /// #1770: when the faces' copies of every edge they share are exact reverses of each other,
    /// the faces unite as they are, and a point 5e-6 pt from another point stays where it is.
    #[test]
    fn faces_whose_copies_of_each_shared_edge_match_unite_as_they_are() {
        let tidy = Tidy::free(crate::DEFAULT_PRECISION);
        let raw = faces_matching();
        let as_they_are = all_contours_to_path(&normalize_bez(&raw, FillRule::NonZero).unwrap(), &tidy);
        assert_eq!(as_they_are.subpaths.len(), 1, "{as_they_are:?}");
        assert_eq!(unite_faces(&raw, &tidy, &std::cell::Cell::new(false)), Some(as_they_are));
    }

    /// A union whose copies of an edge end apart moves its points together though an earlier union
    /// of the same set had no need to (vectorcraft#12847).
    #[test]
    fn a_later_union_moves_points_when_its_copies_of_an_edge_differ() {
        let tidy = Tidy::free(crate::DEFAULT_PRECISION);
        let snap = std::cell::Cell::new(false);
        unite_faces(&faces_matching(), &tidy, &snap).unwrap();
        let later = unite_faces(&faces_apart(0.0, 3e-6, 4e-7), &tidy, &snap).unwrap();
        assert_eq!(later.subpaths.len(), 1, "{later:?}");
        assert!((later.length() - 600.0).abs() < 1e-3, "{} pt of outline", later.length());
    }

    /// #1770: once a union has moved its points together, every later union of the same set does.
    /// After faces whose copies of an edge end apart, the faces whose copies match lose their point
    /// 5e-6 pt from another point.
    #[test]
    fn unions_after_one_that_moved_points_move_them_too() {
        let tidy = Tidy::free(crate::DEFAULT_PRECISION);
        let snap = std::cell::Cell::new(false);
        let first = unite_faces(&faces_apart(0.0, 3e-6, 0.0), &tidy, &snap).unwrap();
        assert_eq!(first.subpaths.len(), 1, "{first:?}");
        let later = unite_faces(&faces_matching(), &tidy, &snap).unwrap();
        let moved = Point::new(-30.0, 50.0 - 5e-6);
        assert!(later.subpaths.iter().flat_map(|sp| &sp.anchors).all(|a| a.p != moved), "{later:?}");
    }

    /// The edge two faces share goes, its copies' handles a rounding error apart, and the rest of
    /// their contours joins up into one. A closed contour that shares no edge stays as it is, and
    /// so does one beside a contour that isn't closed.
    #[test]
    fn contours_join_up_without_the_edge_they_share() {
        let edge = shared_edge();
        let raw = faces_apart(0.0, 0.0, 4e-7);
        let left = without_shared_edges(&raw, 16e-6).expect("a shared edge");
        assert_eq!(left.elements().iter().filter(|el| matches!(el, kurbo::PathEl::MoveTo(_))).count(), 1, "{left:?}");
        assert!((left.perimeter(1e-9) - 600.0).abs() < 1e-9, "{left:?}");
        assert!((signed_area(&left) - signed_area(&raw)).abs() < 1e-3, "{left:?}");
        assert!(left.segments().all(|s| s.eval(0.5).distance(edge.eval(0.5)) > 1.0), "{left:?}");
        let apart = faces_apart(0.0, 0.0, 32e-6);
        assert_eq!(without_shared_edges(&apart, 16e-6), None);
        let alone = rect(0.0, 0.0, 10.0, 10.0).to_bezpath();
        assert_eq!(without_shared_edges(&alone, 16e-6), None);
        let mut open = raw.clone();
        open.move_to((0.0, 300.0));
        open.line_to((50.0, 300.0));
        assert_eq!(without_shared_edges(&open, 16e-6), None);
    }

    /// Faces the Shape Builder found in its planar map with Gap Detection merge in the map too when
    /// the art has as many segments as the map takes and the bridges come on top of them.
    #[test]
    fn bridges_do_not_count_toward_the_segment_cap_of_a_merge() {
        // A tall shape whose left side is a leaning zigzag, one segment under the cap, and a line
        // down it that ends 4 above its bottom side.
        let n = u32::try_from(crate::SHAPE_BUILDER_MAX_SEGMENTS).unwrap() - 4;
        let height = f64::from(n) * 0.25;
        let mut points = vec![Point::new(100.0, 0.0), Point::new(100.0, height)];
        points.extend((0..=n).rev().map(|k| Point::new(-f64::from(k % 2) - f64::from(k) / 1024.0, f64::from(k) * 0.25)));
        let mut shapes = vec![
            Shape::new(PathData::single(SubPath::polyline(&points, true)), FillRule::NonZero, 0),
            Shape::new(shapes::line(Point::new(50.0, -10.0), Point::new(50.0, height - 4.0)), FillRule::NonZero, 1),
        ];
        let segments: usize = shapes.iter().flat_map(|s| &s.path.subpaths).map(SubPath::segment_count).sum();
        assert_eq!(segments, crate::SHAPE_BUILDER_MAX_SEGMENTS);
        let (built, report) = crate::shape_builder_with_gap_report(&shapes, false, 6.0);
        assert_eq!(report.gaps.len(), 1, "{report:?}");
        assert_eq!(built.regions.len(), 2, "the line and its bridge cut the shape in two");
        let faces: Vec<&Region> = built.regions.iter().collect();
        let merger = FaceMerger::with_gap_report(&shapes, &report);
        let known = merger.known.borrow_mut().find_all(&faces);
        let map = merger.planar(&faces, &known, None).expect("the faces merge in the planar map");
        assert_eq!(map.subpaths.len(), 1, "the line between the faces disappears");
        let whole = crate::area(&shapes[0].path, FillRule::NonZero);
        assert!((crate::area(&map, FillRule::NonZero) - whole).abs() < 1e-6 * whole);
        assert_eq!(merger.merge(&faces), map);
        assert!(FaceMerger::with_gap(&shapes, 6.0).lines.is_some(), "a merger that finds the gaps itself counts the same");
        // One more segment of art is past the cap.
        shapes.push(Shape::new(shapes::line(Point::new(200.0, 0.0), Point::new(200.0, 10.0)), FillRule::NonZero, 2));
        assert!(FaceMerger::with_gap_report(&shapes, &report).lines.is_none());
    }

    /// A merge walks the arrangement once for each batch of the faces' coverages. 49 rectangles in
    /// a row, each overlapping the next, make 97 faces, each with a coverage of its own.
    #[test]
    fn merging_many_faces_walks_the_arrangement_a_few_times() {
        let v: Vec<Shape> = (0..49)
            .map(|k| {
                let x = 10.0 * f64::from(k);
                Shape::new(rect(x, 0.0, x + 15.0, 40.0), FillRule::NonZero, 1)
            })
            .collect();
        let faces = regions(&v);
        assert_eq!(faces.len(), 97);
        // The merge takes every face but the one only rectangle 20 covers. That face lies next to
        // merged faces, so the merge also looks for slivers there.
        let left = faces.iter().position(|r| r.sources == [20]).unwrap();
        let picked: Vec<&Region> = faces.iter().enumerate().filter(|(k, _)| *k != left).map(|(_, r)| r).collect();
        let merger = FaceMerger::new(&v);
        CONTOUR_PASSES.with(|n| n.set(0));
        let merged = merger.merge(&picked);
        let passes = CONTOUR_PASSES.with(std::cell::Cell::get);
        assert!(passes <= 8, "{passes} contour passes");
        // The result is the row, 495 pt long, less the 5 pt that only rectangle 20 covers.
        assert_eq!(merged.subpaths.len(), 2, "{merged:?}");
        let area = crate::area(&merged, FillRule::NonZero);
        assert!((area - 490.0 * 40.0).abs() < 1e-6, "{area}");
    }

    /// The merges of one gesture gather the contours of the faces once and measure each region once,
    /// however many inputs lie under the picked faces.
    #[test]
    fn the_merges_of_a_gesture_find_the_faces_once() {
        let bars = (0..5).flat_map(|k| {
            let at = 20.0 * f64::from(k);
            [rect(at, 0.0, at + 15.0, 100.0), rect(0.0, at, 100.0, at + 15.0)]
        });
        let v: Vec<Shape> = bars.map(|p| Shape::new(p, FillRule::NonZero, 1)).collect();
        let faces = regions(&v);
        let picked: Vec<&Region> = faces.iter().filter(|r| r.sources.len() == 2).collect();
        assert_eq!(picked.len(), 25);
        let merger = FaceMerger::new(&v);
        FACE_CONTOURS.with(|n| n.set(0));
        REGIONS_MEASURED.with(|n| n.set(0));
        merger.merge(&picked);
        let gathered = FACE_CONTOURS.with(std::cell::Cell::get);
        for shape in 0..v.len() {
            let kept: Vec<&Region> = faces.iter().filter(|r| r.sources == [shape]).collect();
            let rest = merger.merge_rest(shape, &kept, &picked);
            // Each bar loses the five squares where it crosses the others.
            let area = crate::area(&rest, FillRule::NonZero);
            assert!((area - (15.0 * 100.0 - 5.0 * 225.0)).abs() < 1e-6, "bar {shape}: {area}");
        }
        assert_eq!(FACE_CONTOURS.with(std::cell::Cell::get), gathered, "faces gathered again");
        assert_eq!(REGIONS_MEASURED.with(std::cell::Cell::get), faces.len(), "regions measured");
    }

    /// A region the arrangement can't place, because it has a source past the shapes or no inside,
    /// sends the whole merge to the union of the outlines, which leaves none of the regions out.
    #[test]
    fn a_merge_with_a_region_that_is_no_face_unites_the_outlines() {
        let v = [rect(0.0, 0.0, 20.0, 10.0), rect(10.0, 0.0, 30.0, 10.0)].map(|p| Shape::new(p, FillRule::NonZero, 1));
        let faces = regions(&v);
        let merger = FaceMerger::new(&v);
        let line = PathData::single(SubPath::polyline(&[Point::new(50.0, 0.0), Point::new(60.0, 0.0)], true));
        for (path, sources) in [(rect(50.0, 0.0, 60.0, 10.0), vec![7]), (line, vec![0]), (rect(-0.125, 0.0, 19.875, 10.0), vec![v.len()])] {
            let odd = Region { path, sources };
            let picked: Vec<&Region> = faces.iter().chain([&odd]).collect();
            let known = merger.known.borrow_mut().find_all(&picked);
            assert!(merger.exact(&picked, &known, None).is_none(), "{:?}", odd.sources);
            assert!(merger.planar(&picked, &known, None).is_none(), "{:?}", odd.sources);
            assert_eq!(merger.merge(&picked), merge_regions(&picked), "{:?}", odd.sources);
        }
    }

    /// The arrangement can't place a region far from the shapes, so the merge unites the outlines.
    #[test]
    fn a_merge_of_crossing_shapes_keeps_an_unplaced_region() {
        let shapes = [rect(0.0, 10.0, 30.0, 20.0), rect(10.0, 0.0, 20.0, 30.0)].map(|p| Shape::new(p, FillRule::NonZero, 1));
        let faces = regions(&shapes);
        let overlap = faces.iter().find(|r| r.sources == [0, 1]).expect("the overlap");
        let distant = Region { path: rect(50.0, 0.0, 60.0, 10.0), sources: vec![0] };
        let picked = [overlap, &distant];
        let merger = FaceMerger::new(&shapes);
        assert!(!merger.divided && !merger.touching());
        assert_eq!(merger.merge(&picked), merge_regions(&picked));
    }

    /// A straight line, on its own or there and back.
    fn line(x: f64, closed: bool) -> PathData {
        PathData::single(SubPath::polyline(&[Point::new(x, 0.0), Point::new(x + 10.0, 0.0)], closed))
    }

    /// Two shapes, each a block and two squares. The blocks overlap by a sliver of 0.9 square points,
    /// and the squares by half. In the second list an open path sends the merges to the planar map.
    fn blocks_over_a_sliver() -> [Vec<Shape>; 2] {
        let block = |y0: f64, y1: f64, x: f64| {
            let parts = [rect(0.0, y0, 100.0, y1), rect(x, 0.0, x + 10.0, 10.0), rect(x + 50.0, 0.0, x + 60.0, 10.0)];
            PathData::new(parts.into_iter().flat_map(|p| p.subpaths).collect())
        };
        let closed = [block(0.0, 10.0, 200.0), block(-10.0, 0.009, 205.0)].map(|p| Shape::new(p, FillRule::NonZero, 1)).to_vec();
        let mut open = closed.clone();
        open.push(Shape::new(line(400.0, false), FillRule::NonZero, 1));
        [closed, open]
    }

    /// The sliver between two merged blocks goes in with them, also when a region with the sliver's
    /// coverage merges with them.
    #[test]
    fn a_sliver_joins_a_merge_that_has_a_region_of_its_coverage() {
        for shapes in blocks_over_a_sliver() {
            let faces = crate::shape_builder(&shapes, true).regions;
            let at = |x: f64, y: f64| faces.iter().find(|r| r.contains(Point::new(x, y))).expect("a face");
            let merged = FaceMerger::new(&shapes).merge(&[at(50.0, 5.0), at(50.0, -5.0), at(207.0, 5.0)]);
            assert_eq!(merged.subpaths.len(), 2, "{} shapes: {merged:?}", shapes.len());
            let area = crate::area(&merged, FillRule::NonZero);
            assert!((area - 2050.0).abs() < 1e-3, "{} shapes: {area}", shapes.len());
        }
    }

    #[test]
    fn a_sliver_that_reaches_the_merge_only_through_another_sliver_stays_out() {
        let mut a = rect(0.0, 0.0, 100.0, 100.0);
        a.subpaths.extend(rect(200.0, 10.0, 220.0, 30.0).subpaths);
        let mut b = rect(10.0, -0.009, 90.0, 0.009);
        b.subpaths.extend(rect(210.0, 5.0, 230.0, 35.0).subpaths);
        let closed = [a, b].map(|p| Shape::new(p, FillRule::NonZero, 1)).to_vec();
        let mut open = closed.clone();
        open.push(Shape::new(line(400.0, false), FillRule::NonZero, 1));
        for shapes in [closed, open] {
            let faces = crate::shape_builder(&shapes, true).regions;
            let at = |x, y| faces.iter().find(|r| r.contains(Point::new(x, y))).expect("a face");
            let merger = FaceMerger::new(&shapes);
            let merged = merger.merge(&[at(50.0, 50.0), at(215.0, 20.0)]);
            let bounds = merged.bounds().expect("a merged outline");
            assert!(bounds.y0.abs() < 1e-3, "{} shapes: {bounds:?}", shapes.len());
        }
    }

    // Together the two distant slivers are wide enough to survive the merge.
    #[test]
    fn slivers_away_from_the_merged_faces_stay_out() {
        let join = |parts: [PathData; 2]| PathData::new(parts.into_iter().flat_map(|p| p.subpaths).collect());
        let shapes = [
            join([rect(0.0, 0.0, 100.0, 110.0), rect(300.0, 0.0, 400.0, 0.018)]),
            join([rect(50.0, 10.0, 150.0, 90.0), rect(290.0, 0.009, 410.0, 0.03)]),
        ]
        .map(|p| Shape::new(p, FillRule::NonZero, 1));
        let faces = regions(&shapes);
        let picked: Vec<&Region> = faces.iter().filter(|r| r.sources.contains(&0)).collect();
        assert_eq!(picked.len(), 2, "{faces:?}");
        let merger = FaceMerger::new(&shapes);
        assert!(!merger.divided && !merger.touching());
        let merged = merger.merge(&picked);
        assert_eq!(merged.subpaths.len(), 1, "{merged:?}");
        let area = crate::area(&merged, FillRule::NonZero);
        assert!((area - 11000.0).abs() < 1e-3, "{area}");
    }

    /// When a region that is no face merges with the lower block, their merge is the union of the
    /// outlines, which leaves the sliver out, so the rest of the upper block takes it.
    #[test]
    fn the_rest_takes_the_sliver_that_a_union_of_outlines_leaves_out() {
        for mut shapes in blocks_over_a_sliver() {
            let distant_source = shapes.len();
            shapes.push(Shape::new(rect(600.0, 0.0, 610.0, 10.0), FillRule::NonZero, 1));
            let faces = crate::shape_builder(&shapes, true).regions;
            let at = |x: f64, y: f64| faces.iter().find(|r| r.contains(Point::new(x, y))).expect("a face");
            let kept = [at(50.0, 5.0), at(207.0, 5.0)];
            let merged = [at(50.0, -5.0), at(257.0, 5.0)];
            let merger = FaceMerger::new(&shapes);
            let area = |merged: &[&Region]| crate::area(&merger.merge_rest(0, &kept, merged), FillRule::NonZero);
            let without = 100.0 * 9.991 + 5.0 * 10.0;
            let got = area(&merged);
            assert!((got - without).abs() < 1e-3, "{} shapes: {got}, not {without}", shapes.len());
            let theirs = crate::area(&merger.merge(&merged), FillRule::NonZero);
            assert!((theirs - 1050.9).abs() < 1e-3, "{} shapes: {theirs} with the sliver", shapes.len());
            for (path, sources) in [
                (rect(500.0, 0.0, 510.0, 10.0), vec![7]),
                (merged[0].path.clone(), vec![1, 7]),
                (line(500.0, true), vec![0]),
                (rect(500.0, 0.0, 510.0, 10.0), vec![1]),
                (rect(500.0, 0.0, 510.0, 10.0), vec![1, distant_source]),
                (line(500.0, true), vec![]),
            ] {
                let odd = Region { path, sources };
                let picked = [merged[0], merged[1], &odd];
                assert_eq!(merger.merge(&picked), merge_regions(&picked), "{} shapes, {:?}", shapes.len(), odd.sources);
                let got = area(&picked);
                assert!((got - without - 0.9).abs() < 1e-3, "{} shapes, {:?}: {got} without the sliver", shapes.len(), odd.sources);
            }
        }
    }

    #[test]
    fn a_sliver_already_picked_or_merged_is_not_returned_again() {
        let hole = rect(20.0, 20.0, 80.0, 20.009);
        let mut b = rect(10.0, 10.0, 90.0, 90.0);
        b.subpaths.extend(hole.subpaths.iter().cloned());
        let shapes = [Shape::new(rect(0.0, 0.0, 100.0, 100.0), FillRule::NonZero, 1), Shape::new(b, FillRule::EvenOdd, 1)];
        let arr = arrangement(&shapes, DEFAULT_PRECISION).unwrap();
        let all = Faces::new(&arr);
        let faces = regions_of(&arr);
        let overlap = faces.iter().find(|r| r.sources == [0, 1]).expect("the overlap");
        let sliver = Region { path: hole, sources: vec![0] };
        let mut known = Known::default();
        let mut pick = |regions: &[&Region]| {
            let places = known.find_all(regions);
            all.pick(regions, &places, shapes.len(), &mut known).unwrap()
        };
        let picked = pick(&[overlap]);
        let theirs = pick(&[&sliver]);
        let (found, area) = all.slivers(&arr, &picked, None);
        assert_eq!(found.len(), 1);
        assert_eq!(found, theirs.faces);
        assert!(area > 0.0);

        let with_sliver = pick(&[overlap, &sliver]);
        assert!(all.slivers(&arr, &with_sliver, None).0.is_empty());

        let rest = Rest { shape: 0, merged: vec![&sliver], picked: Some(theirs) };
        assert!(all.slivers(&arr, &picked, Some(&rest)).0.is_empty());
    }

    #[test]
    fn a_known_outline_is_looked_up_again_for_a_different_coverage() {
        let shapes = [rect(0.0, 0.0, 20.0, 10.0), rect(10.0, 0.0, 30.0, 10.0)].map(|p| Shape::new(p, FillRule::NonZero, 1));
        let arr = arrangement(&shapes, DEFAULT_PRECISION).unwrap();
        let all = Faces::new(&arr);
        let faces = regions_of(&arr);
        let face = faces.iter().find(|r| r.sources == [0]).unwrap();
        let overlap = faces.iter().find(|r| r.sources == [0, 1]).unwrap();
        let mut known = Known::default();
        let places = known.find_all(&[face]);
        let first = all.pick(&[face], &places, shapes.len(), &mut known).unwrap();
        assert_eq!(first.faces.len(), 1);

        let other = Region { path: face.path.clone(), sources: overlap.sources.clone() };
        let same = known.find_all(&[&other]);
        assert_eq!(same, places);
        assert!(all.pick(&[&other], &same, shapes.len(), &mut known).is_none());
    }

    /// Two blocks overlap by a sliver that a post cuts in three. The faces left of the post merge on
    /// their own and take the first part, so what is left of the upper block takes the other two: the
    /// middle one lies along the post there and has only corners in common with the merged faces.
    #[test]
    fn a_sliver_beside_the_faces_merged_on_their_own_stays_out_of_the_rest() {
        let mut lower = rect(0.0, -10.0, 100.0, 0.009);
        // A second overlap of the blocks, inside a third shape, puts the lower one over the rest too.
        lower.subpaths.extend(rect(70.0, 5.0, 80.0, 20.0).subpaths);
        let v = [rect(0.0, 0.0, 100.0, 10.0), lower, rect(65.0, 4.0, 85.0, 20.0), rect(50.0, -20.0, 60.0, 20.0)];
        let v = v.map(|p| Shape::new(p, FillRule::NonZero, 0));
        let arr = arrangement(&v, DEFAULT_PRECISION).unwrap();
        let all = Faces::new(&arr);
        let faces = regions(&v);
        let mut known = Known::default();
        let mut pick = |r: &[&Region]| {
            let places = known.find_all(r);
            all.pick(r, &places, v.len(), &mut known).unwrap()
        };
        let left = |r: &&Region| r.contains(Point::new(20.0, 5.0)) || r.contains(Point::new(20.0, -5.0));
        let merged: Vec<&Region> = faces.iter().filter(left).collect();
        assert_eq!(merged.len(), 2);
        let kept: Vec<&Region> = faces.iter().filter(|r| r.sources.contains(&0) && !left(r)).collect();
        let (picked, theirs) = (pick(&kept), pick(&merged));
        let rest = Rest { shape: 0, merged, picked: Some(theirs) };
        let ends = |picked: &faces::Picked, rest: Option<&Rest>| {
            let found = all.slivers(&arr, picked, rest).0;
            let mut ends: Vec<f64> = found.iter().map(|&f| all.contours(&[f]).control_box().x1.round()).collect();
            ends.sort_by(f64::total_cmp);
            ends
        };
        assert_eq!(ends(&picked, Some(&rest)), [60.0, 100.0], "the parts that share an edge with a kept face");
        assert_eq!(ends(rest.picked.as_ref().unwrap(), None), [50.0], "the part between the merged faces");
    }

    /// A face merged on its own ends just short of a sliver, nearer than two copies of one edge can
    /// lie, but has no edge with it. Its merge leaves the sliver out, so the rest takes it.
    #[test]
    fn the_rest_takes_a_sliver_that_a_face_merged_on_its_own_only_comes_near() {
        let squares = [rect(200.0, 0.0, 210.0, 10.0), rect(300.0, 0.0, 310.0, 10.0)];
        let join =
            |first: PathData, more: &[PathData]| PathData::new([first].into_iter().chain(more.iter().cloned()).flat_map(|p| p.subpaths).collect());
        let shapes = [
            join(rect(0.0, -10.0, 100.0, 0.009), &squares),
            join(rect(0.0, 0.0, 100.0, 0.009), &squares),
            join(rect(0.0, 0.009_012, 100.0, 10.0), &squares[1..]),
        ]
        .map(|p| Shape::new(p, FillRule::NonZero, 1));
        for with_open in [false, true] {
            let mut shapes = shapes.to_vec();
            if with_open {
                shapes.push(Shape::new(line(400.0, false), FillRule::NonZero, 1));
            }
            let faces = if with_open { crate::shape_builder(&shapes, true).regions } else { regions(&shapes) };
            let at = |x: f64, y: f64| faces.iter().find(|r| r.contains(Point::new(x, y))).expect("a face");
            let (kept, merged) = ([at(50.0, -5.0), at(205.0, 5.0)], [at(50.0, 5.0), at(305.0, 5.0)]);
            let merger = FaceMerger::new(&shapes);
            if !with_open {
                let slivers = |faces: &[&Region], rest: Option<(usize, &[&Region])>| {
                    let known = merger.known.borrow_mut().find_all(faces);
                    merger.exact(faces, &known, rest).expect("faces of the arrangement").1
                };
                assert_eq!(slivers(&merged, None), 0.0, "the merge of the faces on their own");
                assert!((slivers(&kept, Some((0, &merged))) - 0.9).abs() < 1e-3, "the rest");
            }
            let area = |path: &PathData| crate::area(path, FillRule::NonZero);
            let before: f64 = kept.iter().chain(&merged).map(|r| area(&r.path)).sum();
            let after = area(&merger.merge(&merged)) + area(&merger.merge_rest(0, &kept, &merged));
            // The planar sweep can join the edges across the 0.000012-point gap.
            assert!((after - before - 0.9).abs() < 2e-3, "open path {with_open}: added area {}", after - before);
        }
    }

    /// The merger forgets the regions of earlier merges once it holds more than the limit.
    #[test]
    fn known_regions_go_once_there_are_more_than_the_limit() {
        let faces =
            regions(&[Shape::new(rect(0.0, 0.0, 20.0, 10.0), FillRule::NonZero, 1), Shape::new(rect(10.0, 0.0, 30.0, 10.0), FillRule::NonZero, 1)]);
        let mut known = Known::default();
        assert_eq!(known.find_all(&faces.iter().collect::<Vec<_>>()), [0, 1, 2]);
        known.keep_within(3);
        assert!(known.point(2).is_some(), "three regions are within the limit");
        known.keep_within(2);
        assert_eq!(known.point(0), None);
        assert_eq!(known.find_all(&[&faces[2]]), [0]);
    }

    /// A merge compares only the pieces on the outline of what it merges: the edges between its faces
    /// are known from the arrangement. The outline is the one that comparing every piece gives.
    #[test]
    fn a_merge_leaves_out_the_edges_between_its_faces_before_it_compares_them() {
        let circle = |x: f64, y: f64| shapes::ellipse(Rect::new(x, y, x + 60.0, y + 60.0));
        let grid = (0..4).flat_map(|k| [circle(25.0 * f64::from(k), 0.0), circle(25.0 * f64::from(k), 30.0)]);
        // The last two overlap by less than the precision, which leaves a sliver.
        let blocks = [rect(200.0, 0.0, 210.0, 10.0), rect(200.0, -10.0, 210.0, 0.009)];
        let v: Vec<Shape> = grid.chain(blocks).map(|p| Shape::new(p, FillRule::NonZero, 1)).collect();
        let arr = arrangement(&v, DEFAULT_PRECISION).unwrap();
        let all = Faces::new(&arr);
        let faces = regions(&v);
        let mut known = Known::default();
        for step in 1..5 {
            let picked: Vec<&Region> = faces.iter().step_by(step).collect();
            let places = known.find_all(&picked);
            let picked = all.pick(&picked, &places, v.len(), &mut known).unwrap();
            let slivers = all.slivers(&arr, &picked, None).0;
            let ids: Vec<usize> = picked.faces.iter().chain(&slivers).copied().collect();
            let raw = all.contours(&ids);
            PIECES_COMPARED.with(|n| n.set(0));
            let (snap, whole) = (std::cell::Cell::new(false), std::cell::Cell::new(false));
            let merged = all.unite(&picked, slivers, &arr.tidy, &snap);
            assert_eq!(merged, unite_faces(&raw, &arr.tidy, &whole), "every {step}");
            assert_eq!(snap, whole, "every {step}");
            let (compared, pieces) = (PIECES_COMPARED.with(std::cell::Cell::get), raw.segments().count());
            assert!(compared > 0, "every {step}");
            if step == 1 {
                assert!(3 * compared < pieces, "{compared} of {pieces} pieces compared");
            }
        }
    }

    /// The class of the face on each side of an edge is found once, however many contour passes the
    /// batches of classes take.
    #[test]
    fn faces_are_classified_once_for_every_batch() {
        let v: Vec<Shape> = (0..6)
            .flat_map(|k| {
                let at = 20.0 * f64::from(k);
                [rect(at, 0.0, at + 15.0, 200.0), rect(0.0, at + 40.0, 200.0, at + 55.0)]
            })
            .map(|p| Shape::new(p, FillRule::NonZero, 1))
            .collect();
        let arr = arrangement(&v, DEFAULT_PRECISION).unwrap();
        CONTOUR_PASSES.with(|n| n.set(0));
        COVERS_LISTED.with(|n| n.set(0));
        let faces = regions_of(&arr);
        let passes = CONTOUR_PASSES.with(std::cell::Cell::get);
        let listed = COVERS_LISTED.with(std::cell::Cell::get);
        // The 36 crossings, and each of the 12 bars alone in the pieces between and beside them.
        assert_eq!(faces.iter().filter(|r| r.sources.len() == 2).count(), 36);
        assert!(passes > 1, "{passes}");
        // Finding a coverage lists it once for its hash and once to compare it, and a new one once more.
        let sides = 2 * arr.top.segment_indices().count();
        let coverages = 48;
        assert!(listed <= 2 * sides + 2 * coverages, "{listed} coverages listed for {sides} sides in {passes} passes");
    }

    /// The row of 49 rectangles makes 97 faces: within a limit of 97 or more they are [`regions`]'s
    /// faces, and over a lower one the build stops at the face past it.
    #[test]
    fn regions_within_a_limit_stop_at_the_face_past_it() {
        let v: Vec<Shape> = (0..49)
            .map(|k| {
                let x = 10.0 * f64::from(k);
                Shape::new(rect(x, 0.0, x + 15.0, 40.0), FillRule::NonZero, 1)
            })
            .collect();
        let all = regions(&v);
        assert_eq!(all.len(), 97);
        for limit in [97, 98, usize::MAX] {
            assert_eq!(regions_within(&v, limit).as_ref(), Some(&all), "limit {limit}");
        }
        for limit in [0, 1, 10, 96] {
            FACE_PATHS.with(|n| n.set(0));
            assert_eq!(regions_within(&v, limit), None, "limit {limit}");
            assert_eq!(FACE_PATHS.with(std::cell::Cell::get), limit + 1, "limit {limit}: faces built");
        }
        assert_eq!(regions_within(&[], 0), Some(vec![]));
    }

    /// The lists of inputs a winding covers are found by those inputs, also among lists that share
    /// a hash: here every list is filed under every hash.
    #[test]
    fn cover_ids_tell_apart_lists_with_one_hash() {
        let v: Vec<Shape> = (0..3)
            .map(|k| {
                let x = 10.0 * f64::from(k);
                Shape::new(rect(x, 0.0, x + 15.0, 40.0), FillRule::NonZero, 1)
            })
            .collect();
        let arr = arrangement(&v, DEFAULT_PRECISION).unwrap();
        let lists = vec![vec![0], vec![0, 1], vec![1], vec![1, 2], vec![2]];
        let mut ids = CoverIds::new(lists.clone());
        let all: Vec<usize> = (0..lists.len()).collect();
        for l in &lists {
            ids.by_hash.insert(CoverIds::hash(l.iter().copied()), all.clone());
        }
        let mut seen = vec![false; lists.len()];
        for s in arr.top.segment_indices() {
            let h = s.first_half();
            for w in [arr.top.winding_clockwise(h), arr.top.winding_counter_clockwise(h)] {
                let covered: Vec<usize> = arr.covered(w).collect();
                let want = lists.iter().position(|l| *l == covered);
                assert_eq!(ids.of(&arr, w), want, "{covered:?}");
                if let Some(i) = want {
                    seen[i] = true;
                }
            }
        }
        assert!(seen.iter().all(|s| *s), "every list is next to an edge: {seen:?}");
    }

    /// A frame and the island in its hole, both of one even-odd shape, are two faces with the
    /// same coverage: merging the frame leaves the island out.
    #[test]
    fn merging_a_frame_leaves_out_the_island_in_its_hole() {
        let mut p = rect(0.0, 0.0, 100.0, 100.0);
        p.subpaths.extend(rect(20.0, 20.0, 80.0, 80.0).subpaths);
        p.subpaths.extend(rect(40.0, 40.0, 60.0, 60.0).subpaths);
        let v = [Shape::new(p, FillRule::EvenOdd, 1)];
        let faces = regions(&v);
        assert_eq!(faces.len(), 2);
        let frame = faces.iter().find(|r| r.contains(Point::new(10.0, 10.0))).unwrap();
        let merged = FaceMerger::new(&v).merge(&[frame]);
        let area = crate::area(&merged, FillRule::NonZero);
        assert!((area - (100.0 * 100.0 - 60.0 * 60.0)).abs() < 1e-6, "{area}");
    }

    /// A five-pointed star drawn in one stroke, 100 from middle to point: its sides cross around a
    /// pentagon.
    fn crossing_star(rule: FillRule) -> Shape {
        let corners = [0, 2, 4, 1, 3].map(|k| {
            let a = (-90.0 + 72.0 * f64::from(k)).to_radians();
            Point::new(100.0 * a.cos(), 100.0 * a.sin())
        });
        Shape::new(PathData::single(SubPath::polyline(&corners, true)), rule, 0)
    }

    /// The edges of a path that crosses itself bound Shape Builder regions inside its filled area,
    /// and those regions merge as themselves (vectorcraft#12847).
    #[test]
    fn a_path_that_crosses_itself_bounds_regions_with_its_own_edges() {
        let star = [crossing_star(FillRule::NonZero)];
        let whole = crate::area(&star[0].path, FillRule::NonZero);
        let faces = crate::shape_builder(&star, false).regions;
        assert_eq!(faces.len(), 6, "five points and the pentagon between them");
        assert!(faces.iter().all(|f| f.sources == [0]), "{faces:?}");
        let face_at = |x: f64, y: f64| faces.iter().find(|f| f.contains(Point::new(x, y))).unwrap();
        let (top, middle) = (face_at(0.0, -70.0), face_at(0.0, 0.0));
        let merger = FaceMerger::new(&star);
        let merged = |picked: &[&Region]| {
            let m = merger.merge(picked);
            let want: f64 = picked.iter().map(|r| crate::area(&r.path, FillRule::NonZero)).sum();
            let got = crate::area(&m, FillRule::NonZero);
            assert!((got - want).abs() < 1e-6, "{got} of {want}");
            m.subpaths.len()
        };
        assert_eq!(merged(&[top]), 1);
        assert_eq!(merged(&[top, middle]), 1, "the edge between them goes");
        let all: Vec<&Region> = faces.iter().collect();
        assert_eq!(merged(&all), 1);
        // The area `regions` gives for the whole star still merges as itself.
        let filled = regions(&star);
        assert_eq!(filled.len(), 1);
        let area = crate::area(&merger.merge(&[&filled[0]]), FillRule::NonZero);
        assert!((area - whole).abs() < 1e-6, "{area} of {whole}");
    }

    /// A closed ring of six curves, each of which crosses itself: six equal petals around a middle
    /// area, whose outline winds the other way (vectorcraft#12847).
    fn petals(turn: f64) -> PathData {
        let anchors = (0..6)
            .map(|k| {
                let a = (60.0 * f64::from(k) + turn).to_radians();
                let at = Point::new(100.0 * a.cos(), 100.0 * a.sin());
                craft_geom::Anchor::smooth(at, at + kurbo::Vec2::new(-a.sin(), a.cos()) * 400.0)
            })
            .collect();
        PathData::single(SubPath { anchors, closed: true })
    }

    /// A loop that one curve makes by crossing itself is a face of its own, whichever way it is
    /// turned (vectorcraft#12847).
    #[test]
    fn the_loops_of_curves_that_cross_themselves_are_faces() {
        for turn in [0.0, 7.0, 15.0, 30.0, 45.0] {
            let path = petals(turn);
            let signed = signed_area(&path.to_bezpath()).abs();
            let shapes = [Shape::new(path.clone(), FillRule::NonZero, 0)];
            for faces in [regions(&shapes), crate::shape_builder(&shapes, false).regions] {
                let mut areas: Vec<f64> = faces.iter().map(|f| crate::area(&f.path, FillRule::NonZero)).collect();
                areas.sort_by(f64::total_cmp);
                let [small @ .., large] = areas.as_slice() else { panic!("turned {turn}: no faces") };
                assert_eq!(small.len() + 1, 7, "turned {turn}: {areas:?}");
                let petal = small[0];
                assert!(small.iter().all(|a| (a - petal).abs() < 0.1), "turned {turn}, equal petals: {areas:?}");
                // The six petals count against the middle in the area of the whole outline.
                let sides = [*large, 6.0 * petal];
                assert!(((sides[0] - sides[1]).abs() - signed).abs() < 1.0, "turned {turn}: {areas:?} of {signed}");
                let united = crate::area(&crate::unite_all(&[(&path, FillRule::NonZero)]), FillRule::NonZero);
                assert!((united - sides[0] - sides[1]).abs() < 1.0, "turned {turn}: {united} united, {areas:?}");
            }
        }
    }

    /// Each edge of a path that crosses itself is cut out alone, the loop of one curve included,
    /// though the path passes the edge's ends twice.
    #[test]
    fn cut_out_takes_one_edge_of_a_path_that_crosses_itself() {
        let length = |p: &PathData| p.to_bezpath().perimeter(1e-6);
        for path in [crossing_star(FillRule::NonZero).path, petals(0.0), petals(7.0)] {
            let edges = crate::shape_builder(&[Shape::new(path.clone(), FillRule::NonZero, 0)], true).edges;
            assert!(edges.len() >= 10, "five points or six petals and the edges between them: {}", edges.len());
            let total = length(&path);
            assert!((edges.iter().map(|e| length(&e.path)).sum::<f64>() - total).abs() < 0.01, "the edges are the whole outline");
            for e in &edges {
                let piece = &e.path.subpaths[0];
                let rest = crate::cut_out(&path, piece, true, 0.03).unwrap();
                let (left, cut) = (length(&rest), length(&e.path));
                assert!((left + cut - total).abs() < 0.01, "{left} left and {cut} cut of {total}");
                assert!(rest.subpaths.iter().all(|s| !s.closed));
                let middle = piece.segment(0).eval(0.5);
                let off = rest.nearest(middle).map_or(f64::INFINITY, |(.., d)| d);
                assert!(off > 0.5, "the edge at {middle:?} is gone: {off}");
            }
        }
    }

    /// A line that runs back over where it started is cut to its last side, though the points a
    /// quarter of the way along that side and at its middle are touched by the sides before it.
    #[test]
    fn cut_out_takes_a_side_that_runs_through_points_the_line_passed_before() {
        let to = |pts: &[(f64, f64)]| SubPath::polyline(&pts.iter().copied().map(Point::from).collect::<Vec<_>>(), false);
        // The straight side's quarter point is at 25 of 160, where the line starts.
        for (start, piece) in [(25.0, [(0.0, 0.0), (160.0, 0.0)]), (80.0, [(160.0, 0.0), (0.0, 0.0)])] {
            let before = [(start, 0.0), (start, 10.0), (0.0, 10.0), (0.0, 0.0)];
            let path = PathData::single(to(&[&before[..], &[(160.0, 0.0)]].concat()));
            let rest = crate::cut_out(&path, &to(&piece), false, 0.03).expect("a side of the line");
            let left: Vec<Point> = rest.subpaths.iter().flat_map(|s| s.anchors.iter().map(|a| a.p)).collect();
            assert_eq!(left, before.map(Point::from));
        }
    }

    #[test]
    fn cut_out_takes_the_whole_line_with_a_short_end_segment() {
        let [a, b, c] = [(0.0, 0.0), (0.02, 0.0), (100.0, 0.0)].map(Point::from);
        for points in [[a, b, c], [c, b, a]] {
            let path = PathData::single(SubPath::polyline(&points, false));
            for ends in [[a, c], [c, a]] {
                let piece = SubPath::polyline(&ends, false);
                let rest = crate::cut_out(&path, &piece, false, 0.03).unwrap();
                assert!(rest.subpaths.is_empty());
            }
        }
    }

    /// Two anchors at one place close to the line's end don't stop a cut that runs to that end.
    #[test]
    fn cut_out_runs_on_past_two_anchors_at_one_place() {
        let [a, b, c] = [(0.0, 0.0), (0.015625, 0.0), (100.0, 0.0)].map(Point::from);
        for points in [[a, b, b, c], [c, b, b, a]] {
            let path = PathData::single(SubPath::polyline(&points, false));
            for ends in [[a, c], [c, a]] {
                let rest = crate::cut_out(&path, &SubPath::polyline(&ends, false), false, 0.03).unwrap();
                assert!(rest.subpaths.is_empty(), "{rest:?}");
            }
        }
    }

    #[test]
    fn cut_out_stops_at_the_first_pass_near_the_end() {
        let [a, b, c] = [(0.0, 0.0), (110.0, 0.0), (100.0, 0.01)].map(Point::from);
        let path = PathData::single(SubPath::polyline(&[a, b, c], false));
        let piece = SubPath::polyline(&[a, c], false);
        let rest = crate::cut_out(&path, &piece, false, 0.03).unwrap();
        assert_eq!(rest.subpaths.len(), 1);
        let left = &rest.subpaths[0];
        assert!(!left.closed);
        assert_eq!(left.anchors.len(), 3);
        assert!(left.anchors[0].p.distance(Point::new(100.0, 0.0)) < 0.03);
        assert_eq!(left.anchors[1].p, b);
        assert_eq!(left.anchors[2].p, c);
        assert!((rest.to_bezpath().perimeter(1e-6) - 20.0).abs() < 0.1);
    }

    #[test]
    fn cut_out_distinguishes_equal_length_routes() {
        let to = |pts: &[(f64, f64)]| SubPath::polyline(&pts.iter().copied().map(Point::from).collect::<Vec<_>>(), false);
        for shared in [20.0, 100.0] {
            let a = (0.0, 0.0);
            let b = (shared, 0.0);
            let top = (shared + 30.0, 40.0);
            let bottom = (shared + 30.0, -40.0);
            let c = (shared + 60.0, 0.0);
            let d = (shared + 80.0, 0.0);
            let path = PathData::single(to(&[a, b, top, c, d, a, b, bottom, c, d]));
            for (cut, keep) in [(bottom, top), (top, bottom)] {
                let piece = to(&[a, b, cut, c, d]);
                let rest = crate::cut_out(&path, &piece, false, 0.03).expect("the matching route");
                let distance = |p| rest.nearest(Point::from(p)).map_or(f64::INFINITY, |(.., d)| d);
                assert!(distance(keep) < 0.03, "the other route remains");
                assert!(distance(cut) > 0.5, "the matching route is gone");
            }
        }
    }

    #[test]
    fn cut_out_distinguishes_long_routes_that_differ_in_one_curve() {
        let points: Vec<Point> = (0..=64).map(|i| Point::new(i as f64 * 10.0, 0.0)).collect();
        let route = |height| {
            let mut sp = SubPath::polyline(&points, false);
            sp.anchors[23].h_out = Point::new(233.0, height);
            sp.anchors[24].h_in = Point::new(237.0, height);
            sp
        };
        let (top, bottom) = (route(5.0), route(-5.0));
        let path = PathData::single(SubPath::of(top.anchors.iter().chain(bottom.anchors.iter()).copied().collect(), false));
        for (cut, keep) in [(&top, &bottom), (&bottom, &top)] {
            let rest = crate::cut_out(&path, cut, false, 0.03).expect("the matching route");
            let distance = |sp: &SubPath| rest.nearest(sp.segment(23).eval(0.5)).map_or(f64::INFINITY, |(.., d)| d);
            assert!(distance(keep) < 0.03, "the other route remains");
            assert!(distance(cut) > 0.5, "the matching route is gone");
        }
    }

    #[test]
    fn cut_out_takes_the_whole_closed_outline_in_either_direction() {
        let corners = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)].map(Point::from);
        let path = PathData::single(SubPath::polyline(&corners, true));
        let [a, b, c, d] = corners;
        for points in [[b, c, d, a], [b, a, d, c]] {
            let piece = SubPath::polyline(&points, true);
            let rest = crate::cut_out(&path, &piece, false, 0.001).unwrap();
            assert!(rest.subpaths.is_empty());
        }
    }

    /// A subpath drawn twice over passes its piece's ends on the way. It still goes whole, and a
    /// piece that goes round only once still leaves the other round.
    #[test]
    fn cut_out_takes_the_whole_of_a_subpath_that_traces_itself_again() {
        let to = |pts: &[(f64, f64)], closed| SubPath::polyline(&pts.iter().copied().map(Point::from).collect::<Vec<_>>(), closed);
        let square = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        let twice = [square, square].concat();
        let there_and_back = [(0.0, 0.0), (100.0, 0.0), (0.0, 0.0), (100.0, 0.0)];
        for (path, rounds) in [(to(&twice, true), 2.0), (to(&there_and_back, false), 3.0)] {
            let length = PathData::single(path.clone()).length();
            for piece in [path.clone(), SubPath { anchors: path.anchors.iter().rev().copied().collect(), closed: path.closed }] {
                let rest = crate::cut_out(&PathData::single(path.clone()), &piece, false, 0.03).expect("the whole subpath");
                assert!(rest.is_empty(), "{rest:?}");
            }
            let once = if path.closed { to(&square, true) } else { to(&there_and_back[..2], false) };
            let rest = crate::cut_out(&PathData::single(path), &once, false, 0.03).expect("one round");
            assert!((rest.length() - length * (1.0 - 1.0 / rounds)).abs() < 0.1, "{rest:?}");
        }
    }

    /// A subpath whose anchor lies further from the piece than the tolerance is not the one to cut, also when the
    /// insides of its curves run on the piece.
    #[test]
    fn cut_out_leaves_a_path_that_strays_from_the_piece_at_an_anchor() {
        use craft_geom::Anchor;
        let tol = 0.001;
        let p = Point::new;
        let line = |x0: f64, x1: f64| SubPath::polyline(&[p(x0, 0.0), p(x1, 0.0)], false);
        for off in [0.0, 3.0 * tol] {
            // A quarter, half and three quarters of the way along, its curves are within the tolerance.
            let anchors = vec![
                Anchor::with_handles(p(0.0, 0.0), p(0.0, 0.0), p(10.0 / 3.0, off / 9.0)),
                Anchor::with_handles(p(10.0, off), p(20.0 / 3.0, -4.0 * off / 9.0), p(40.0 / 3.0, -4.0 * off / 9.0)),
                Anchor::with_handles(p(20.0, 0.0), p(50.0 / 3.0, off / 9.0), p(20.0, 0.0)),
                Anchor::corner(p(100.0, 0.0)),
            ];
            let path = PathData::new(vec![line(45.0, 55.0), SubPath::new(anchors, false)]);
            let rest = crate::cut_out(&path, &line(0.0, 100.0), false, tol);
            assert_eq!(rest, (off == 0.0).then(|| PathData::single(line(45.0, 55.0))), "{off} away");
        }
    }

    /// A loop of one curve, closed by a segment with no length, goes whole: that segment is not left.
    #[test]
    fn cut_out_takes_a_whole_loop_of_one_curve() {
        let mut bp = BezPath::new();
        bp.move_to((0.0, 0.0));
        bp.curve_to((120.0, 100.0), (-120.0, 100.0), (0.0, 0.0));
        let open = PathData::from_bezpath(&bp).subpaths[0].clone();
        assert_eq!(open.anchors.len(), 2);
        let path = PathData::single(SubPath { closed: true, ..open.clone() });
        let edges = crate::shape_builder(&[Shape::new(path.clone(), FillRule::NonZero, 0)], true).edges;
        assert_eq!(edges.len(), 1);
        for piece in [&open, &edges[0].path.subpaths[0]] {
            let rest = crate::cut_out(&path, piece, false, 0.03).expect("the loop");
            assert!(rest.subpaths.is_empty(), "{rest:?}");
        }
    }

    /// An outline that starts part of the way along a curve takes the whole subpath, leaving no
    /// speck where its two ends meet.
    #[test]
    fn cut_out_takes_a_whole_outline_that_starts_inside_a_curve() {
        use kurbo::ParamCurve;
        let path = shapes::ellipse(Rect::new(0.0, 0.0, 130.0, 70.0));
        let ring = &path.subpaths[0];
        for at in [0.137, 0.31, 0.5, 0.77] {
            let mut bp = BezPath::new();
            bp.move_to(ring.segment(0).eval(at));
            let runs = [(0, at..1.0), (1, 0.0..1.0), (2, 0.0..1.0), (3, 0.0..1.0), (0, 0.0..at)];
            for c in runs.map(|(k, r)| ring.segment(k).subsegment(r)) {
                bp.curve_to(c.p1, c.p2, c.p3);
            }
            let piece = PathData::from_bezpath(&bp);
            let rest = crate::cut_out(&path, &piece.subpaths[0], false, 0.001).expect("the outline of the ellipse");
            assert!(rest.subpaths.is_empty(), "from {at}: {rest:?}");
        }
    }

    #[test]
    fn cut_out_rejects_a_straight_piece_across_a_long_detour() {
        let to = |pts: &[(f64, f64)]| SubPath::polyline(&pts.iter().copied().map(Point::from).collect::<Vec<_>>(), false);
        // Every point of the piece is on the path, but the path takes a detour at its middle.
        let path = PathData::single(to(&[(0.0, 0.0), (50.0, 0.0), (60.0, 100.0), (40.0, 100.0), (50.0, 0.0), (100.0, 0.0)]));
        let piece = to(&[(0.0, 0.0), (100.0, 0.0)]);
        assert_eq!(crate::cut_out(&path, &piece, false, 0.03), None);
    }

    /// Two triangles touch the ends of one side of a sliver, and the blocks above and below it lie
    /// along its sides: its area counts in a merge of the blocks, and not in one of the triangles.
    #[test]
    fn a_sliver_counts_only_beside_a_face_that_shares_an_edge_with_it() {
        let to = |pts: &[(f64, f64)]| SubPath::polyline(&pts.iter().copied().map(Point::from).collect::<Vec<_>>(), true);
        let block = |y0: f64, y1: f64| to(&[(0.0, y0), (10.0, y0), (10.0, y1), (0.0, y1)]);
        let above = PathData::new(vec![block(0.0, 10.0), to(&[(0.0, 0.0), (-20.0, -5.0), (-20.0, -1.0)])]);
        let below = PathData::new(vec![block(-10.0, 0.009), to(&[(10.0, 0.0), (30.0, -5.0), (30.0, -1.0)])]);
        let shapes = [Shape::new(above, FillRule::NonZero, 0), Shape::new(below, FillRule::NonZero, 1)];
        let faces = regions(&shapes);
        let at = |x: f64, y: f64| faces.iter().find(|r| r.contains(Point::new(x, y))).expect("a face");
        let merger = FaceMerger::new(&shapes);
        let slivers = |picked: &[&Region]| {
            let known = merger.known.borrow_mut().find_all(picked);
            merger.exact(picked, &known, None).expect("faces of the arrangement").1
        };
        assert!((slivers(&[at(5.0, 5.0), at(5.0, -5.0)]) - 0.09).abs() < 1e-4, "the blocks");
        assert_eq!(slivers(&[at(-15.0, -3.0), at(25.0, -3.0)]), 0.0, "the triangles");
    }

    /// A third shape cuts the sliver between two blocks in three. The last part meets the picked
    /// faces only through the middle one, and runs on between two faces that are not picked.
    #[test]
    fn a_sliver_that_meets_the_faces_through_another_does_not_count() {
        let shapes = [rect(0.0, 0.0, 100.0, 10.0), rect(0.0, -10.0, 100.0, 0.009), rect(40.0, -20.0, 60.0, 20.0)];
        let shapes = shapes.map(|p| Shape::new(p, FillRule::NonZero, 0));
        let faces = regions(&shapes);
        let at = |x: f64, y: f64| faces.iter().find(|r| r.contains(Point::new(x, y))).expect("a face");
        let picked = [at(20.0, 5.0), at(20.0, -5.0), at(50.0, 5.0), at(50.0, -5.0)];
        let merger = FaceMerger::new(&shapes);
        let known = merger.known.borrow_mut().find_all(&picked);
        let slivers = merger.exact(&picked, &known, None).expect("faces of the arrangement").1;
        assert!((slivers - 0.54).abs() < 1e-4, "{slivers}, not the first two parts");
    }

    /// The area of a sliver is not lost to rounding far from the origin.
    #[test]
    fn a_sliver_far_from_the_origin_keeps_its_area() {
        for at in [0.0, 1e9] {
            let block = |y0: f64, y1: f64| Shape::new(rect(at, at + y0, at + 10.0, at + y1), FillRule::NonZero, 0);
            let shapes = [block(0.0, 10.0), block(-10.0, 0.009)];
            let faces = regions(&shapes);
            let picked: Vec<&Region> = faces.iter().collect();
            assert_eq!(picked.len(), 2, "at {at}: {faces:?}");
            let merger = FaceMerger::new(&shapes);
            let known = merger.known.borrow_mut().find_all(&picked);
            let slivers = merger.exact(&picked, &known, None).expect("faces of the arrangement").1;
            assert!((slivers - 0.09).abs() < 1e-3, "at {at}: {slivers}");
        }
    }

    /// One sweep gives the area that is compared with the faces' both with the slivers and without.
    #[test]
    fn a_merge_is_measured_with_and_without_its_slivers_in_one_sweep() {
        use crate::boolean::NORMALIZE_SWEEPS;
        let triangle = PathData::single(SubPath::polyline(&[(0.0, 0.0), (10.0, 0.0), (0.0, 10.0)].map(Point::from), true));
        for (area, off) in [(50.0, 0.0), (49.0, 0.0), (48.0, 1.0)] {
            NORMALIZE_SWEEPS.with(|n| n.set(0));
            let got = Size { area, slack: 0.0 }.off(&triangle, 1.0);
            assert!((got - off).abs() < 1e-6, "{got} off {area}, not {off}");
            assert_eq!(NORMALIZE_SWEEPS.with(std::cell::Cell::get), 1, "sweeps for {area}");
        }
    }

    /// The area of a small subpath inside a large one is within what refitting the large outline may
    /// change, and a merge of the whole face still keeps it.
    #[test]
    fn a_small_subpath_inside_a_large_one_stays_in_the_merge_of_the_whole_face() {
        let square = |at: f64, side: f64| shapes::rectangle(Rect::new(at, at, at + side, at + side));
        let path = PathData::new([square(0.0, 1000.0), square(100.0, 1.0)].into_iter().flat_map(|p| p.subpaths).collect());
        let shapes = [Shape::new(path, FillRule::NonZero, 0)];
        let merger = FaceMerger::new(&shapes);
        let merged = |r: &Region| crate::area(&merger.merge(&[r]), FillRule::NonZero);
        let whole = regions(&shapes);
        assert_eq!(whole.len(), 1);
        assert!((merged(&whole[0]) - 1e6).abs() < 1e-3, "{}", merged(&whole[0]));
        let mut parts: Vec<f64> = crate::shape_builder(&shapes, false).regions.iter().map(merged).collect();
        parts.sort_by(f64::total_cmp);
        assert_eq!(parts.len(), 2, "{parts:?}");
        assert!((parts[0] - 1.0).abs() < 1e-3 && (parts[1] - (1e6 - 1.0)).abs() < 1e-3, "{parts:?}");
    }

    /// The region around a small subpath merges without it, also where another path's two subpaths on
    /// top of each other lie across the region and bound nothing.
    #[test]
    fn a_region_under_coincident_subpaths_merges_without_the_small_subpath_in_it() {
        let square = |at: f64, side: f64| shapes::rectangle(Rect::new(at, at, at + side, at + side));
        let join = |parts: [PathData; 2]| PathData::new(parts.into_iter().flat_map(|p| p.subpaths).collect());
        let shapes = [
            Shape::new(join([square(0.0, 1000.0), square(100.0, 1.0)]), FillRule::NonZero, 0),
            Shape::new(join([square(500.0, 200.0), square(500.0, 200.0)]), FillRule::EvenOdd, 1),
        ];
        let regions: Vec<Region> = crate::shape_builder(&shapes, false).regions.into_iter().filter(|r| !r.sources.is_empty()).collect();
        assert_eq!(regions.len(), 2, "the small subpath and the area around it");
        let around = regions.iter().find(|r| r.contains(Point::new(300.0, 300.0))).expect("the area around it");
        let merged = FaceMerger::new(&shapes).merge(&[around]);
        assert_eq!(merged.subpaths.len(), 2, "the outline and the hole");
        let area = crate::area(&merged, FillRule::NonZero);
        assert!((area - (1e6 - 1.0)).abs() < 1e-3, "{area}");
    }

    /// The middle of a ring of looped curves, cut up by a second ring over it, merges back without
    /// the loops at its corners.
    #[test]
    fn faces_whose_outline_turns_where_a_curve_crosses_itself_merge_without_its_loop() {
        let shapes = [petals(0.0), petals(15.0)].map(|p| Shape::new(p, FillRule::NonZero, 0));
        let ring = shapes[0].path.to_bezpath();
        let middle = ring.winding(Point::ORIGIN);
        let faces = crate::shape_builder(&shapes, false).regions;
        let inside = |r: &&Region| crate::interior_point(&r.path).is_some_and(|p| ring.winding(p) == middle);
        let picked: Vec<&Region> = faces.iter().filter(inside).collect();
        assert!(picked.len() > 1, "{} faces", picked.len());
        let merged = FaceMerger::new(&shapes).merge(&picked);
        let alone = crate::shape_builder(&shapes[..1], false).regions;
        let want = alone.iter().find(|r| r.path.to_bezpath().winding(Point::ORIGIN) != 0).expect("the middle of the ring");
        let [got, want] = [&merged, &want.path].map(|p| signed_area(&p.to_bezpath()).abs());
        assert!((got - want).abs() < 10.0, "{got}, not {want}, as near as refitting lets it be");
    }

    /// With the even-odd rule the pentagon is a pocket that nothing fills, and no edge runs inside
    /// a filled area: the filled areas are the regions, as [`regions`] gives them.
    #[test]
    fn an_even_odd_path_that_crosses_itself_has_no_edge_inside_its_filled_areas() {
        let star = [crossing_star(FillRule::EvenOdd)];
        let filled = undivided_regions(&star, DEFAULT_PRECISION, usize::MAX, None).unwrap();
        assert_eq!(filled.len(), 5);
        let faces = crate::shape_builder(&star, false).regions;
        assert_eq!(faces.len(), 6);
        assert_eq!(faces.iter().filter(|f| f.sources.is_empty()).count(), 1, "the pentagon");
        assert_eq!(undivided_regions(&star, DEFAULT_PRECISION, 1, None), None, "more pieces than the limit");
    }

    /// Two subpaths on top of each other change nothing about an even-odd fill, though the winding
    /// differs by two across them: they bound no region. A non-zero path's do.
    #[test]
    fn coincident_subpaths_of_an_even_odd_path_bound_no_region() {
        let squares = |rule, inner: usize| {
            let mut path = rect(0.0, 0.0, 100.0, 100.0);
            path.subpaths.extend((0..inner).flat_map(|_| rect(30.0, 30.0, 70.0, 70.0).subpaths));
            [Shape::new(path, rule, 0)]
        };
        let areas = |shapes: &[Shape]| {
            let mut areas: Vec<f64> =
                crate::shape_builder(shapes, false).regions.iter().map(|r| crate::area(&r.path, FillRule::NonZero).round()).collect();
            areas.sort_by(f64::total_cmp);
            areas
        };
        assert_eq!(areas(&squares(FillRule::EvenOdd, 2)), [10_000.0]);
        assert_eq!(areas(&squares(FillRule::EvenOdd, 3)), [1_600.0, 8_400.0], "an odd number of them cuts a hole");
        assert_eq!(areas(&squares(FillRule::NonZero, 2)), [1_600.0, 8_400.0]);
        assert!(!FaceMerger::new(&squares(FillRule::EvenOdd, 2)).divided);
        assert!(FaceMerger::new(&squares(FillRule::NonZero, 2)).divided);
    }

    /// A path has the same regions whether or not another path in the selection crosses itself: the
    /// star's own edges divide the star and not the square, whose two inner outlines cancel out.
    #[test]
    fn a_path_that_crosses_itself_does_not_divide_another_path() {
        let inner = [(1030.0, 30.0), (1070.0, 30.0), (1070.0, 70.0), (1030.0, 70.0)].map(Point::from);
        let mut back = inner;
        back.reverse();
        for (rule, second) in [(FillRule::EvenOdd, inner), (FillRule::EvenOdd, back), (FillRule::NonZero, back)] {
            let mut path = rect(1000.0, 0.0, 1100.0, 100.0);
            path.subpaths.extend([inner, second].map(|p| SubPath::polyline(&p, true)));
            let alone = [Shape::new(path, rule, 0)];
            assert_eq!(crate::shape_builder(&alone, false).regions.len(), 1, "{rule:?}");
            let shapes = [alone[0].clone(), crossing_star(FillRule::NonZero)];
            let built = crate::shape_builder(&shapes, true);
            assert_eq!(built.edges.len(), 12, "{rule:?}: the inner outline is still an edge");
            let (squares, star): (Vec<&Region>, Vec<&Region>) = built.regions.iter().partition(|r| r.sources == [0]);
            assert_eq!((squares.len(), star.len()), (1, 6), "{rule:?}");
            let merger = FaceMerger::new(&shapes);
            let merged = |faces: &[&Region]| crate::area(&merger.merge(faces), FillRule::NonZero);
            assert!((merged(&squares) - 1e4).abs() < 1e-6, "{rule:?}: {}", merged(&squares));
            let both = [squares[0], star[0]];
            assert!((merged(&both) - 1e4 - merged(&star[..1])).abs() < 1e-6, "{rule:?}: {}", merged(&both));
        }
    }

    #[test]
    fn divide_open_paths_cut_faces_without_taking_the_cutters_paint() {
        let line = |a: (f64, f64), b: (f64, f64)| shapes::line(Point::from(a), Point::from(b));
        let mut cases = vec![
            ("horizontal", vec![line((-10.0, 50.0), (110.0, 50.0))], 2),
            ("reverse", vec![line((110.0, 50.0), (-10.0, 50.0))], 2),
            ("vertical", vec![line((50.0, -10.0), (50.0, 110.0))], 2),
            ("diagonal", vec![line((-10.0, -10.0), (110.0, 110.0))], 2),
            ("crossed", vec![line((-10.0, 50.0), (110.0, 50.0)), line((50.0, -10.0), (50.0, 110.0))], 4),
            ("outside", vec![line((-10.0, 150.0), (110.0, 150.0))], 1),
            ("dangling", vec![line((-10.0, 50.0), (50.0, 50.0))], 1),
            ("boundary", vec![line((-10.0, 0.0), (110.0, 0.0))], 1),
            ("tangent", vec![line((-10.0, 10.0), (10.0, -10.0))], 1),
        ];
        let mut curve = BezPath::new();
        curve.move_to((-10.0, 50.0));
        curve.curve_to((30.0, 15.0), (70.0, 85.0), (110.0, 50.0));
        cases.push(("curved", vec![PathData::from_bezpath(&curve)], 2));
        let mut bent = BezPath::new();
        bent.move_to((-10.0, 25.0));
        bent.line_to((50.0, 75.0));
        bent.line_to((110.0, 25.0));
        cases.push(("bent", vec![PathData::from_bezpath(&bent)], 2));
        for (label, cutters, count) in cases {
            let mut inputs = vec![Shape::new(rect(0.0, 0.0, 100.0, 100.0), FillRule::NonZero, 7)];
            inputs.extend(cutters.into_iter().map(|p| Shape::new(p, FillRule::NonZero, 99)));
            let divided = pathfinder(PathfinderOp::Divide, &inputs);
            assert_eq!(divided.len(), count, "{label}");
            assert!(divided.iter().all(|s| s.key == 7 && s.path.subpaths.iter().all(|sp| sp.closed)), "{label}");
            let total: f64 = divided.iter().map(|s| crate::area(&s.path, s.rule)).sum();
            assert!((total - 10000.0).abs() < 0.01, "{label}: area {total}");
            for p in [Point::new(20.0, 31.0), Point::new(79.0, 37.0), Point::new(81.0, 68.0), Point::new(17.0, 85.0)] {
                assert_eq!(divided.iter().filter(|s| s.path.to_bezpath().winding(p) != 0).count(), 1, "{label}: {p:?}");
            }
        }
    }

    #[test]
    fn divide_open_paths_preserve_frontmost_fills_and_holes() {
        let cutter = || Shape::new(shapes::line(Point::new(-10.0, 50.0), Point::new(160.0, 50.0)), FillRule::NonZero, 99);
        let inputs = [
            Shape::new(rect(0.0, 0.0, 100.0, 100.0), FillRule::NonZero, 7),
            Shape::new(rect(50.0, 0.0, 150.0, 100.0), FillRule::NonZero, 8),
            cutter(),
        ];
        let faces = pathfinder(PathfinderOp::Divide, &inputs);
        assert_eq!(faces.len(), 6);
        assert_eq!(faces.iter().filter(|s| s.key == 7).count(), 2);
        assert_eq!(faces.iter().filter(|s| s.key == 8).count(), 4);
        let total: f64 = faces.iter().map(|s| crate::area(&s.path, s.rule)).sum();
        assert!((total - 15000.0).abs() < 1e-6);
        let mut ring = rect(0.0, 0.0, 100.0, 100.0);
        ring.subpaths.extend(rect(30.0, 30.0, 70.0, 70.0).subpaths);
        let faces = pathfinder(PathfinderOp::Divide, &[Shape::new(ring, FillRule::EvenOdd, 7), cutter()]);
        assert_eq!(faces.len(), 2);
        assert!(faces.iter().all(|s| s.key == 7 && s.path.to_bezpath().winding(Point::new(50.0, 40.0)) == 0));
        let total: f64 = faces.iter().map(|s| crate::area(&s.path, s.rule)).sum();
        assert!((total - 8400.0).abs() < 1e-6);
    }

    #[test]
    fn divide_open_paths_retains_the_existing_segment_cap() {
        let mut inputs = vec![Shape::new(rect(0.0, 0.0, 100.0, 100.0), FillRule::NonZero, 7)];
        // The square's four sides and one line past the cap.
        let n = crate::SHAPE_BUILDER_MAX_SEGMENTS - 3;
        inputs.extend((0..n).map(|_| Shape::new(shapes::line(Point::new(-10.0, 50.0), Point::new(110.0, 50.0)), FillRule::NonZero, 99)));
        let faces = pathfinder(PathfinderOp::Divide, &inputs);
        assert_eq!(faces.len(), 1, "a segment past the cap falls back to filled areas");
        assert_eq!(faces[0].key, 7);
        assert!((crate::area(&faces[0].path, faces[0].rule) - 10000.0).abs() < 1e-6);
        // The checked Divide reports that it left the lines out.
        assert_eq!(try_pathfinder_with(PathfinderOp::Divide, &inputs, DEFAULT_PRECISION), Err(crate::TooManyPieces));
    }

    fn old_trim(shapes: &[Shape], precision: f64) -> Vec<Shape> {
        let n = shapes.len();
        let Some(arr) = arrangement(shapes, precision) else { return Vec::new() };
        (0..n)
            .flat_map(|i| {
                let c = arr.contours_where(|w| arr.covered(w).next_back() == Some(i)).unwrap();
                one(all_contours_to_path(&c, &arr.tidy), shapes[i].key)
            })
            .collect()
    }

    fn old_crop(shapes: &[Shape], precision: f64) -> Vec<Shape> {
        let n = shapes.len();
        if n < 2 {
            return Vec::new();
        }
        let Some(arr) = arrangement(shapes, precision) else { return Vec::new() };
        (0..n - 1)
            .flat_map(|i| {
                let c = arr
                    .contours_where(|w| {
                        let mut c = arr.covered(w).rev();
                        c.next() == Some(n - 1) && c.next() == Some(i)
                    })
                    .unwrap();
                one(all_contours_to_path(&c, &arr.tidy), shapes[i].key)
            })
            .collect()
    }

    #[test]
    fn trim_and_crop_differential_matches_reference_on_overlapping_shapes() {
        let shapes = vec![
            Shape::new(rect(0.0, 0.0, 60.0, 60.0), FillRule::NonZero, 1),
            Shape::new(rect(30.0, 0.0, 90.0, 60.0), FillRule::NonZero, 2),
            Shape::new(rect(15.0, 15.0, 75.0, 75.0), FillRule::NonZero, 3),
            Shape::new(rect(40.0, 40.0, 100.0, 100.0), FillRule::NonZero, 4),
        ];

        let trim_actual = pathfinder_with(PathfinderOp::Trim, &shapes, DEFAULT_PRECISION);
        let trim_expected = old_trim(&shapes, DEFAULT_PRECISION);
        assert_eq!(trim_actual.len(), trim_expected.len(), "trim shape count must match");
        for (actual, expected) in trim_actual.iter().zip(&trim_expected) {
            assert_eq!(actual.key, expected.key);
            assert_eq!(actual.path, expected.path, "subpath order and contours must match reference trim");
        }

        let crop_actual = pathfinder_with(PathfinderOp::Crop, &shapes, DEFAULT_PRECISION);
        let crop_expected = old_crop(&shapes, DEFAULT_PRECISION);
        assert_eq!(crop_actual.len(), crop_expected.len(), "crop shape count must match");
        for (actual, expected) in crop_actual.iter().zip(&crop_expected) {
            assert_eq!(actual.key, expected.key);
            assert_eq!(actual.path, expected.path, "subpath order and contours must match reference crop");
        }

        // Test with shape that has no face left (completely covered by front shape)
        let covered = vec![
            Shape::new(rect(10.0, 10.0, 20.0, 20.0), FillRule::NonZero, 10), // inside shape 20
            Shape::new(rect(0.0, 0.0, 50.0, 50.0), FillRule::NonZero, 20),
        ];
        let trim_cov_actual = pathfinder_with(PathfinderOp::Trim, &covered, DEFAULT_PRECISION);
        let trim_cov_expected = old_trim(&covered, DEFAULT_PRECISION);
        assert_eq!(trim_cov_actual.len(), 1);
        assert_eq!(trim_cov_actual, trim_cov_expected);
    }

    /// Merge with one contour pass per distinct key, each face of a key its own result.
    fn old_merge(shapes: &[Shape], precision: f64) -> Vec<Shape> {
        let Some(arr) = arrangement(shapes, precision) else { return Vec::new() };
        let mut keys: Vec<u64> = Vec::new();
        for s in shapes {
            if !keys.contains(&s.key) {
                keys.push(s.key);
            }
        }
        let mut out = Vec::new();
        for k in keys {
            let c = arr.contours_where(|w| arr.covered(w).next_back().is_some_and(|t| shapes[t].key == k)).unwrap();
            for g in c.grouped() {
                out.extend(one(contours_to_path(&c, g, &arr.tidy), k));
            }
        }
        out
    }

    /// Overlapping squares on a grid with repeated fills, touching squares with two fills, and a
    /// fill's island inside a hole of the same fill, with another fill around it: Merge gives the
    /// same results, in the same order, as a contour pass per fill.
    #[test]
    fn merge_matches_a_contour_pass_per_fill() {
        let mut grid = Vec::new();
        for row in 0..5u32 {
            for col in 0..5u32 {
                let (x, y) = (10.0 * f64::from(col), 10.0 * f64::from(row));
                grid.push(Shape::new(rect(x, y, x + 15.0, y + 15.0), FillRule::NonZero, u64::from((row * 5 + col) * 7 % 4)));
            }
        }
        let mut ring = rect(0.0, 0.0, 100.0, 100.0);
        ring.subpaths.extend(rect(30.0, 30.0, 70.0, 70.0).subpaths);
        let nested = vec![
            Shape::new(ring, FillRule::EvenOdd, 1),
            Shape::new(rect(40.0, 40.0, 60.0, 60.0), FillRule::NonZero, 2),
            Shape::new(rect(45.0, 45.0, 55.0, 55.0), FillRule::NonZero, 1),
        ];
        // A fill's island sits inside a ring of another fill that shares no point with it, both
        // inside a hole of the first fill.
        let mut frame = rect(0.0, 0.0, 100.0, 100.0);
        frame.subpaths.extend(rect(30.0, 30.0, 70.0, 70.0).subpaths);
        let mut between = rect(35.0, 35.0, 65.0, 65.0);
        between.subpaths.extend(rect(42.0, 42.0, 58.0, 58.0).subpaths);
        let apart = vec![
            Shape::new(frame, FillRule::EvenOdd, 1),
            Shape::new(between, FillRule::EvenOdd, 3),
            Shape::new(rect(45.0, 45.0, 55.0, 55.0), FillRule::NonZero, 1),
        ];
        let touching: Vec<Shape> = (0..16u32)
            .map(|k| {
                let (x, y) = (10.0 * f64::from(k % 4), 10.0 * f64::from(k / 4));
                Shape::new(rect(x, y, x + 10.0, y + 10.0), FillRule::NonZero, u64::from((k % 4 + k / 4) % 2))
            })
            .collect();
        for (label, shapes) in [("grid", grid), ("nested", nested), ("apart", apart), ("touching", touching)] {
            let actual = pathfinder_with(PathfinderOp::Merge, &shapes, DEFAULT_PRECISION);
            let expected = old_merge(&shapes, DEFAULT_PRECISION);
            assert!(!expected.is_empty(), "{label}");
            assert_eq!(actual, expected, "{label}");
        }
    }

    /// A merger that takes over the sweep of the map its faces come from merges them as one that
    /// sweeps the shapes again does, also where a shape crosses itself.
    #[test]
    fn a_merger_takes_over_the_sweep_of_the_map() {
        let squares = vec![
            Shape::new(rect(0.0, 0.0, 60.0, 60.0), FillRule::NonZero, 1),
            Shape::new(rect(30.0, 30.0, 90.0, 90.0), FillRule::EvenOdd, 2),
            Shape::new(rect(50.0, 10.0, 80.0, 50.0), FillRule::NonZero, 3),
        ];
        for shapes in [squares, vec![crossing_star(FillRule::NonZero)]] {
            let (map, report, sweep) = crate::shape_builder_with_sweep(&shapes, false, 0.0);
            let again = FaceMerger::with_gap_report(&shapes, &report);
            let merger = FaceMerger::with_sweep(&shapes, &report, &sweep);
            assert!(Arc::ptr_eq(merger.arr.as_ref().unwrap(), sweep.arr.as_ref().unwrap()));
            assert_eq!(merger.divided, again.divided);
            for picked in [&map.regions.iter().collect::<Vec<_>>()[..], &map.regions.iter().step_by(2).collect::<Vec<_>>()] {
                let merged = merger.merge(picked);
                assert!(!merged.is_empty());
                assert_eq!(merged, again.merge(picked));
            }
        }
    }

    #[test]
    fn a_merger_with_bridged_gaps_skips_the_filled_sweep() {
        let circle = |x, y, key| Shape::new(shapes::ellipse(Rect::new(x - 10.0, y - 10.0, x + 10.0, y + 10.0)), FillRule::NonZero, key);
        let side = 20.02;
        let height = side * 3f64.sqrt() / 2.0;
        let shapes = [circle(0.0, 0.0, 0), circle(side, 0.0, 1), circle(side / 2.0, height, 2)];
        let middle = Point::new(side / 2.0, height / 3.0);
        let (unbridged, _, sweep) = crate::shape_builder_with_sweep(&shapes, false, 0.0);
        assert!(sweep.arr.is_some());
        assert!(unbridged.regions.iter().all(|face| !face.contains(middle)));

        let (bridged, report) = crate::shape_builder_with_gap_report(&shapes, false, 0.05);
        assert!(!report.gaps.is_empty());
        let pocket = bridged.regions.iter().find(|face| face.contains(middle)).expect("the bridges enclose the pocket");
        let merger = FaceMerger::with_sweep(&shapes, &report, &sweep);
        assert!(merger.arr.is_none());
        let merged = merger.merge(&[pocket]);
        assert_ne!(merged.to_bezpath().winding(middle), 0);
        assert_eq!(merged, FaceMerger::with_gap_report(&shapes, &report).merge(&[pocket]));
    }

    /// A map made without a sweep of its shapes' filled areas, or whose sweep left a shape out,
    /// gives an empty one, and the merger then sweeps the shapes itself. So does a merger of other
    /// shapes than the sweep's.
    #[test]
    fn a_merger_without_a_sweep_to_take_over_sweeps_the_shapes() {
        let square = |rule| Shape::new(rect(0.0, 0.0, 60.0, 60.0), rule, 1);
        let line = Shape::new(PathData::single(SubPath::polyline(&[Point::new(-9.0, 9.0), Point::new(90.0, 40.0)], false)), FillRule::NonZero, 2);
        let nothing = Shape::new(PathData::default(), FillRule::NonZero, 3);
        // Three contours and three shapes: the first shape has two of the contours.
        let mut dotted = square(FillRule::NonZero);
        dotted.path.subpaths.push(SubPath::polyline(&[Point::new(5.0, 5.0)], false));
        let apart = Shape::new(rect(100.0, 0.0, 160.0, 60.0), FillRule::NonZero, 2);
        let split = vec![dotted, apart, nothing.clone()];
        for shapes in [vec![square(FillRule::NonZero), line], vec![nothing, square(FillRule::NonZero)], split.clone()] {
            assert!(crate::shape_builder_with_sweep(&shapes, false, 0.0).2.arr.is_none());
        }
        let (map, report, sweep) = crate::shape_builder_with_sweep(&split, false, 0.0);
        let merged = FaceMerger::with_sweep(&split, &report, &sweep).merge(&map.regions.iter().collect::<Vec<_>>());
        assert_eq!(merged.subpaths.len(), 2);
        let (_, report, sweep) = crate::shape_builder_with_sweep(&[square(FillRule::NonZero)], false, 0.0);
        let other = [square(FillRule::EvenOdd)];
        for (shapes, sweep) in [(&other, &sweep), (&other, &FilledSweep::default())] {
            let merger = FaceMerger::with_sweep(shapes, &report, sweep);
            assert_eq!(merger.arr.as_ref().unwrap().rules, [FillRule::EvenOdd]);
        }
        let resized = [Shape::new(rect(0.0, 0.0, 80.0, 60.0), FillRule::NonZero, 1)];
        let merger = FaceMerger::with_sweep(&resized, &report, &sweep);
        assert!(!Arc::ptr_eq(merger.arr.as_ref().unwrap(), sweep.arr.as_ref().unwrap()));
        let regions = regions(&resized);
        let merged = merger.merge(&regions.iter().collect::<Vec<_>>());
        assert_eq!(merged.bounds(), resized[0].path.bounds());
    }

    /// 40 squares in a row, each overlapping the next and each with a fill of its own: Merge walks
    /// the arrangement a few times, not once per fill.
    #[test]
    fn merge_with_many_fills_walks_the_arrangement_a_few_times() {
        let v: Vec<Shape> = (0..40u32)
            .map(|k| {
                let x = 10.0 * f64::from(k);
                Shape::new(rect(x, 0.0, x + 15.0, 40.0), FillRule::NonZero, u64::from(k))
            })
            .collect();
        CONTOUR_PASSES.with(|n| n.set(0));
        let merged = pathfinder_with(PathfinderOp::Merge, &v, DEFAULT_PRECISION);
        let passes = CONTOUR_PASSES.with(std::cell::Cell::get);
        assert!(passes <= 8, "{passes} contour passes");
        assert_eq!(merged.len(), 40);
        assert!(merged.iter().enumerate().all(|(k, s)| s.key == k as u64));
    }

    /// A curve with the ends of a line that passes within 0.25 pt of the line's middle, and whose
    /// own middle is within 0.25 pt of the line, but which runs about 23 pt past the line's start:
    /// the middles and ends of the two pieces match, and the two are still not one edge.
    #[test]
    fn along_closely_checks_curves_between_the_middles_of_their_pieces() {
        let line = [PathSeg::Line(Line::new((100.0, 0.0), (0.0, 0.0)))];
        let curve = [PathSeg::Cubic(kurbo::CubicBez::new((0.0, 0.0), (-54.56, 0.4537), (198.85, 0.0963), (100.0, 0.0)))];
        assert!(along(&line, &curve, 0.25), "the middles and ends match");
        assert!(!along_closely(&line, &curve, 0.25));
        assert!(!along_closely(&curve, &line, 0.25));
        let same = [PathSeg::Line(Line::new((0.0, 0.0), (100.0, 0.0)))];
        assert!(along_closely(&line, &same, 0.25));
    }

    /// A curve 1.05 pt from a line at its middle and under 1 pt from it at its thirds: with a
    /// control polygon under three times the tolerance long, the samples still take in the middle.
    #[test]
    fn along_closely_samples_the_middle_of_a_short_piece() {
        let line = [PathSeg::Line(Line::new((0.15, 0.0), (0.0, 0.0)))];
        let curve = [PathSeg::Cubic(kurbo::CubicBez::new((0.0, 0.0), (0.05, 1.4), (0.1, 1.4), (0.15, 0.0)))];
        assert!(!along_closely(&curve, &line, 1.0));
    }

    /// Pieces whose control points pair up within the tolerance are one edge, copies included.
    #[test]
    fn along_closely_takes_pieces_whose_control_points_pair_up() {
        let a = [
            PathSeg::Cubic(kurbo::CubicBez::new((0.0, 0.0), (10.0, 20.0), (30.0, 20.0), (40.0, 0.0))),
            PathSeg::Line(Line::new((40.0, 0.0), (80.0, 0.0))),
        ];
        let reversed: Vec<PathSeg> = a.iter().rev().map(|s| s.reverse()).collect();
        assert!(along_closely(&a, &reversed, 0.01));
        let shifted: Vec<PathSeg> = reversed.iter().map(|s| kurbo::Affine::translate((0.0, 0.2)) * *s).collect();
        assert!(along_closely(&a, &shifted, 0.25));
        assert!(!along_closely(&a, &shifted, 0.1));
    }
}
