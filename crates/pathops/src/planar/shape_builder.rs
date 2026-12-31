use super::index::{RectIndex, segment_footprint};
use super::map::{build, filled_faces};
use super::*;
use crate::addons::pathtools::slice;
use crate::boolean::fill_bezpath;
use crate::pathfinder::Found;
use crate::{FilledSweep, PathOpsError};

/// Most segments the Shape Builder sweeps into its planar map (open paths as edges, the gaps closed
/// paths enclose, outline edges); past this only the filled areas count. The map costs about what
/// the filled areas' arrangement does (both near linear in the input; the cap was 4096 while
/// finding each edge's source scanned every segment, #937), so this only bounds the time a hover
/// can take on art far past what a drawing holds.
pub const SHAPE_BUILDER_MAX_SEGMENTS: usize = 65_536;

/// Most pieces the sweep may cut the Shape Builder's paths into, where they cross each other and
/// where an open path is traced there and back: twice [`SHAPE_BUILDER_MAX_SEGMENTS`], what open
/// paths that cross nothing make at that cap. Paths that cross many times make far more pieces
/// than they have segments (400 circles stacked nearly on top of each other, 1,600 segments, make
/// about 320,000), and the regions and edges built from them took minutes and gigabytes of memory.
/// Past this the Shape Builder skips the full map and keeps only the regions of the filled areas,
/// which are capped on their own: when the open paths alone cross too often, a filled shape apart
/// from them still has its region.
pub const SHAPE_BUILDER_MAX_MAP_EDGES: usize = 2 * SHAPE_BUILDER_MAX_SEGMENTS;

/// The paths have more than [`SHAPE_BUILDER_MAX_SEGMENTS`] segments, or the sweep cut them into
/// more than [`SHAPE_BUILDER_MAX_MAP_EDGES`] pieces, or they exceed the sweep's work budget.
/// Their planar map was not built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooManyPieces;

impl std::fmt::Display for TooManyPieces {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the paths have too many segments or pieces")
    }
}

impl std::error::Error for TooManyPieces {}

/// The Shape Builder's arrangement: see [`shape_builder`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BuilderArrangement {
    pub regions: Vec<Region>,
    /// The pieces of the paths with no closed subpath, keyed by input index.
    pub lines: Vec<Shape>,
    /// The pieces of the other paths' outlines, keyed by input index (the front-most where inputs
    /// share one); only when asked for.
    pub edges: Vec<Shape>,
    /// The pieces of the paths with no closed subpath that lie under the outline of a closed path
    /// in front of them, or along another such path in front of them, keyed by input index. No
    /// piece of theirs is in `lines`; there the edge is the path's in front (in `edges` when it is
    /// a closed path's and they were asked for, else in `lines`).
    pub lines_under: Vec<Shape>,
}

/// Does any of `shapes` have an open subpath (a cutting edge for the Shape Builder)?
pub fn has_open_path(shapes: &[Shape]) -> bool {
    shapes.iter().flat_map(|s| &s.path.subpaths).any(|sp| !sp.closed && sp.anchors.len() >= 2)
}

/// Shape Builder regions of `shapes` (back → front), the pieces of their open paths and, with
/// `edges`, the pieces of their outlines (what erasing an edge deletes).
///
/// Closed paths bound regions with their filled areas, as in [`regions`](crate::regions), and the
/// gaps they enclose that nothing fills are regions too (empty `sources`), such as the middle of
/// four circles that touch (#1691). Where a non-zero path crosses itself or its subpaths overlap,
/// its own outline bounds regions too, wherever its winding changes: a five-pointed star drawn in
/// one stroke has six (vectorcraft#12847). Open paths (the caller closes the ones whose fill should count)
/// are cutting edges: a line across a shape splits it, lines around an area enclose a region
/// nothing fills, and each path with no closed subpath comes back cut wherever another path meets
/// it, as pieces keyed by its index in `shapes`. Outlines are cut the same way. With more than
/// [`SHAPE_BUILDER_MAX_SEGMENTS`] segments or a map that can't be built, only the filled areas
/// count and there are no pieces. The same happens when the sweep cuts the paths into more than
/// [`SHAPE_BUILDER_MAX_MAP_EDGES`] pieces; the filled areas are then capped on their own. They
/// then have no regions when they alone are cut into more pieces than that, and a filled area
/// thinner than the precision is dropped as a sliver, as in [`regions`](crate::regions).
pub fn shape_builder(shapes: &[Shape], edges: bool) -> BuilderArrangement {
    shape_builder_with_gap(shapes, edges, 0.0)
}

/// Most distance (document units) a Shape Builder gap may span.
pub const SHAPE_BUILDER_MAX_GAP: f64 = 72.0;

/// Gap detection is skipped when the full Shape Builder map cannot use the bridges.
fn gap_distance(shapes: &[Shape], gap: f64) -> Option<f64> {
    (gap.is_finite()
        && gap > 0.0
        && shapes.iter().flat_map(|s| &s.path.subpaths).map(|sp| sp.segment_count()).sum::<usize>() <= SHAPE_BUILDER_MAX_SEGMENTS)
        .then(|| gap.min(SHAPE_BUILDER_MAX_GAP))
}

fn gap_report(shapes: &[Shape], gap: f64) -> GapSearchReport {
    gap_distance(shapes, gap).map(|gap| find_gaps_with_report(shapes, gap)).unwrap_or_default()
}

/// [`gap_report`], failing when either gap search exceeds its work budget.
fn try_gap_report(shapes: &[Shape], gap: f64) -> Result<GapSearchReport, TooManyPieces> {
    Ok(match gap_distance(shapes, gap) {
        Some(gap) => GapSearchReport { searched: true, gaps: try_find_gaps(shapes, gap)?, ..Default::default() },
        None => GapSearchReport::default(),
    })
}

/// Original inputs and the shared detector's temporary, unfilled bridges. Keep the originals'
/// order and keys so only their split pieces can be returned as art.
pub(crate) fn inputs_with_gaps(shapes: &[Shape], gaps: &[[Point; 2]]) -> Vec<Shape> {
    let mut closed = shapes.to_vec();
    if !gaps.is_empty() {
        let path = PathData::new(gaps.iter().map(|g| SubPath::polyline(g, false)).collect());
        closed.push(Shape::new(path, FillRule::NonZero, u64::MAX));
    }
    closed
}

pub(crate) fn gap_inputs(shapes: &[Shape], gap: f64) -> Vec<Shape> {
    inputs_with_gaps(shapes, &gap_report(shapes, gap).gaps)
}

/// [`shape_builder`] with Gap Detection: loose ends and near approaches between
/// disjoint closed contours within `gap` (document units) are bridged for the regions
/// they bound, so a region left open by a small gap is found. A `gap` of 0 is
/// [`shape_builder`]. The bridges are in no region's sources and in no piece
/// of `lines` or `edges`. If the closed-contour search exceeds its work budget,
/// only loose-end gaps are used.
pub fn shape_builder_with_gap(shapes: &[Shape], edges: bool, gap: f64) -> BuilderArrangement {
    builder(shapes, edges, gap, DEFAULT_PRECISION)
}

/// The arrangement and the bridges and limits of the exact gap search used to build it.
/// A skipped gap search has an empty report. The planar map retains its normal fallback.
pub fn shape_builder_with_gap_report(shapes: &[Shape], edges: bool, gap: f64) -> (BuilderArrangement, GapSearchReport) {
    let report = gap_report(shapes, gap);
    let arrangement = builder_from_gaps(shapes, edges, &report.gaps, DEFAULT_PRECISION, true).0;
    (arrangement, report)
}

/// Like [`shape_builder_with_gap_report`], but exposes line pieces from mixed paths as well.
///
/// Open contours cut faces independently of the closed contours in the same input. The returned
/// face sources and piece keys still index the original input slice. Callers can process both
/// the faces and the line pieces for a mixed input.
pub fn shape_builder_with_mixed_lines(shapes: &[Shape], edges: bool, gap: f64) -> (BuilderArrangement, GapSearchReport) {
    let (arrangement, report, _) = mixed_line_arrangement(shapes, edges, gap_report(shapes, gap), false);
    (arrangement, report)
}

/// The mixed-line arrangement, failing when the gap search exceeds its work budget.
pub fn try_shape_builder_with_mixed_lines(shapes: &[Shape], edges: bool, gap: f64) -> Result<(BuilderArrangement, GapSearchReport), TooManyPieces> {
    let (arrangement, report, _) = mixed_line_arrangement(shapes, edges, try_gap_report(shapes, gap)?, false);
    Ok((arrangement, report))
}

/// [`shape_builder_with_mixed_lines`] and the sweep of the filled areas it was made from, which
/// [`FaceMerger::with_sweep`](crate::FaceMerger::with_sweep) takes to merge the regions.
/// The gap search is skipped when `gap` is zero, negative, or non-finite, or when the inputs exceed
/// [`SHAPE_BUILDER_MAX_SEGMENTS`]. Otherwise, the search distance is capped at [`SHAPE_BUILDER_MAX_GAP`].
pub fn shape_builder_with_sweep(shapes: &[Shape], edges: bool, gap: f64) -> (BuilderArrangement, GapSearchReport, FilledSweep) {
    mixed_line_arrangement(shapes, edges, gap_report(shapes, gap), true)
}

/// [`shape_builder_with_sweep`], failing when the gap search exceeds its work budget.
/// The gap search is skipped when `gap` is zero, negative, or non-finite, or when the inputs exceed
/// [`SHAPE_BUILDER_MAX_SEGMENTS`]. Otherwise, the search distance is capped at [`SHAPE_BUILDER_MAX_GAP`].
pub fn try_shape_builder_with_sweep(
    shapes: &[Shape],
    edges: bool,
    gap: f64,
) -> Result<(BuilderArrangement, GapSearchReport, FilledSweep), TooManyPieces> {
    Ok(mixed_line_arrangement(shapes, edges, try_gap_report(shapes, gap)?, true))
}

/// The arrangement of `shapes` cut by the open contours of each and bridged as `report` says. The
/// sweep is empty unless `keep_sweep` is set: it is dropped early, before another one is made.
fn mixed_line_arrangement(
    shapes: &[Shape],
    edges: bool,
    report: GapSearchReport,
    keep_sweep: bool,
) -> (BuilderArrangement, GapSearchReport, FilledSweep) {
    let mut owners = Vec::new();
    let mut contours = Vec::new();
    for (i, shape) in shapes.iter().enumerate() {
        let (closed, open): (Vec<_>, Vec<_>) = shape.path.subpaths.iter().cloned().partition(|sp| sp.closed);
        for subpaths in [closed, open] {
            if !subpaths.is_empty() {
                owners.push(i);
                contours.push(Shape::new(PathData::new(subpaths), shape.rule, i as u64));
            }
        }
    }
    let mut sweep = FilledSweep::default();
    let kept = keep_sweep.then_some(&mut sweep);
    let (mut result, _, filled) = builder_from_gaps_impl(&contours, edges, &report.gaps, DEFAULT_PRECISION, Some(shapes), kept);
    if filled.is_some() {
        return (result, report, sweep);
    }
    // The sweep numbers its inputs as `contours` does: a shape with no subpaths is not among them,
    // and one with closed and open subpaths is among them twice.
    if !owners.iter().copied().eq(0..shapes.len()) {
        sweep = FilledSweep::default();
    }
    for face in &mut result.regions {
        for source in &mut face.sources {
            *source = owners[*source];
        }
        face.sources.dedup();
    }
    for piece in result.lines.iter_mut().chain(&mut result.lines_under).chain(&mut result.edges) {
        piece.key = owners[piece.key as usize] as u64;
    }
    (result, report, sweep)
}

/// [`shape_builder_with_gap_report`], failing before building the map if either gap search
/// exceeds its work budget. The planar map retains its normal fallback and segment cap.
pub fn try_shape_builder_with_gap_report(shapes: &[Shape], edges: bool, gap: f64) -> Result<(BuilderArrangement, GapSearchReport), TooManyPieces> {
    let report = try_gap_report(shapes, gap)?;
    let arrangement = builder_from_gaps(shapes, edges, &report.gaps, DEFAULT_PRECISION, true).0;
    Ok((arrangement, report))
}

/// [`shape_builder_with_gap`] refitting its results to `precision` (Pathfinder Options › Precision).
pub(crate) fn builder(shapes: &[Shape], edges: bool, gap: f64, precision: f64) -> BuilderArrangement {
    builder_capped(shapes, edges, gap, precision, true).0
}

/// An arrangement, the outcome of its full map, and that of the filled areas when they stand in for the
/// map.
type Capped = (BuilderArrangement, Result<(), PathOpsError>, Option<Result<(), PathOpsError>>);

/// [`builder`] and its outcomes ([`Capped`]). `fallback` allows a filled-area sweep when
/// the inputs exceed the map's size or work limits.
pub(crate) fn builder_capped(shapes: &[Shape], edges: bool, gap: f64, precision: f64, fallback: bool) -> Capped {
    builder_from_gaps(shapes, edges, &gap_report(shapes, gap).gaps, precision, fallback)
}

fn builder_from_gaps(shapes: &[Shape], edges: bool, gaps: &[[Point; 2]], precision: f64, fallback: bool) -> Capped {
    builder_from_gaps_impl(shapes, edges, gaps, precision, fallback.then_some(shapes), None)
}

fn builder_from_gaps_impl(
    shapes: &[Shape],
    edges: bool,
    gaps: &[[Point; 2]],
    precision: f64,
    fallback: Option<&[Shape]>,
    sweep: Option<&mut FilledSweep>,
) -> Capped {
    let has_open = has_open_path(shapes);
    let segments: usize = shapes.iter().flat_map(|s| &s.path.subpaths).map(|sp| sp.segment_count()).sum();
    let capped = segments > SHAPE_BUILDER_MAX_SEGMENTS;
    let inputs = if capped {
        vec![]
    } else {
        let mut inputs = inputs_with_gaps(shapes, gaps);
        for (i, s) in inputs.iter_mut().take(shapes.len()).enumerate() {
            s.key = i as u64;
        }
        inputs
    };
    let bridged = inputs.len() > shapes.len();
    let built = if capped { Err(TooManyPieces) } else { build(&inputs, precision, shapes.len()) };
    let (planar, outcome) = match built {
        Ok(Some(built)) => (Some(built), Ok(())),
        Ok(None) if segments == 0 && !bridged => (None, Ok(())),
        Ok(None) => {
            // Classify the refusal in the original coordinates.
            let paths: Vec<_> = inputs.iter().map(|s| fill_bezpath(&s.path)).collect();
            (None, Err(eps_for(&paths).err().unwrap_or(PathOpsError::Degenerate)))
        }
        Err(TooManyPieces) => (None, Err(PathOpsError::TooComplex)),
    };
    let planar = planar.filter(|(faces, pieces, _)| !faces.is_empty() || !pieces.is_empty());
    let Some((faces, pieces, under)) = planar else {
        if outcome == Err(PathOpsError::TooComplex) && fallback.is_none() {
            return (BuilderArrangement::default(), outcome, None);
        }
        let (regions, filled) = filled_regions(fallback.unwrap_or(shapes), precision, sweep);
        return (BuilderArrangement { regions, ..Default::default() }, outcome, Some(filled));
    };
    let is_line = |i: u64| shapes.get(i as usize).is_some_and(|s| !s.path.subpaths.iter().any(|sp| sp.closed));
    let (lines, outline): (Vec<Shape>, Vec<Shape>) = pieces.into_iter().partition(|e| is_line(e.key));
    // The bridges split filled faces too: a near-tangent circle inside a larger
    // one divides its annulus even though the larger circle fills that space.
    let filled = if has_open || bridged {
        None
    } else {
        // Where an outline crosses itself its edges run through filled areas too, and where
        // outlines touch inside another shape only the map parts the areas on either side.
        let parted = |regions: &[Region]| {
            let mut spare: HashMap<&[usize], isize> = HashMap::new();
            for r in regions {
                *spare.entry(&r.sources).or_default() += 1;
            }
            for f in faces.iter().filter(|f| !f.sources.is_empty()) {
                *spare.entry(&f.sources).or_default() -= 1;
            }
            spare.values().any(|&n| n < 0)
        };
        crate::pathfinder::undivided_regions(shapes, precision, SHAPE_BUILDER_MAX_MAP_EDGES, sweep)
            .filter(|r| !parted(r))
            .or_else(|| filled_faces(&inputs, precision))
    };
    let regions = match filled {
        // The filled areas, then the gaps.
        Some(mut regions) => {
            // A face with no interior sample also has no sources. It is not a confirmed gap.
            regions.extend(faces.into_iter().filter(|f| f.sources.is_empty() && interior_point(&f.path).is_some()));
            regions
        }
        // Open paths and bridges cut the filled areas.
        None => faces,
    };
    let arrangement = BuilderArrangement {
        regions,
        lines: if has_open { lines } else { Vec::new() },
        edges: if edges { outline } else { Vec::new() },
        lines_under: if has_open { under } else { Vec::new() },
    };
    (arrangement, outcome, None)
}

/// The regions of the shapes' filled areas. Open cutting edges are left out, including those
/// belonging to an input with closed contours, and the regions keep the original indices.
/// The sweep is saved when it uses every input in its original order.
/// There are none when the sweep cuts the filled shapes into more than [`SHAPE_BUILDER_MAX_MAP_EDGES`] pieces.
/// A work, storage or edge limit returns [`PathOpsError::TooComplex`]. A contour error comes with the faces that were found.
fn filled_regions(shapes: &[Shape], precision: f64, sweep: Option<&mut FilledSweep>) -> Found<Region> {
    let refused = (Vec::new(), Err(PathOpsError::TooComplex));
    if shapes.iter().all(|s| s.path.subpaths.iter().all(|sp| sp.closed)) {
        return crate::pathfinder::regions_capped_with_sweep(shapes, precision, SHAPE_BUILDER_MAX_MAP_EDGES, sweep).unwrap_or(refused);
    }
    let mut keep = Vec::new();
    let mut kept = Vec::new();
    for (i, shape) in shapes.iter().enumerate() {
        let closed: Vec<_> = shape.path.subpaths.iter().filter(|sp| sp.closed).cloned().collect();
        if !closed.is_empty() {
            keep.push(i);
            kept.push(Shape::new(PathData::new(closed), shape.rule, shape.key));
        }
    }
    let (regions, outcome) = crate::pathfinder::regions_capped(&kept, precision, SHAPE_BUILDER_MAX_MAP_EDGES).unwrap_or(refused);
    let regions = regions
        .into_iter()
        .map(|mut r| {
            r.sources.retain_mut(|s| {
                let Some(&original) = keep.get(*s) else { return false };
                *s = original;
                true
            });
            r
        })
        .collect();
    (regions, outcome)
}

#[cfg(test)]
#[test]
fn filled_regions_omit_open_contours_and_keep_source_indices() {
    let open = SubPath::polyline(&[Point::new(20.0, 0.0), Point::new(30.0, 0.0), Point::new(25.0, 10.0)], false);
    let closed = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0), Point::new(0.0, 10.0)], true);
    let shapes =
        [Shape::new(PathData::single(open.clone()), FillRule::NonZero, 0), Shape::new(PathData::new(vec![closed, open]), FillRule::NonZero, 1)];
    let mut sweep = FilledSweep::default();
    let (regions, outcome) = filled_regions(&shapes, DEFAULT_PRECISION, Some(&mut sweep));
    assert_eq!(outcome, Ok(()));
    assert!(sweep.arr.is_none());
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].sources, vec![1]);
    assert_eq!(regions[0].path.bounds(), Some(kurbo::Rect::new(0.0, 0.0, 10.0, 10.0)));
    // Without open contours the sweep is of every shape, and is kept.
    let whole = [Shape::new(regions[0].path.clone(), FillRule::EvenOdd, 0)];
    assert_eq!(filled_regions(&whole, DEFAULT_PRECISION, Some(&mut sweep)).0.len(), 1);
    assert_eq!(sweep.arr.map(|a| a.rules.clone()), Some(vec![FillRule::EvenOdd]));
    // With and without open contours, a failed contour pass is reported.
    for shapes in [&shapes[..], &whole] {
        let lost = crate::boolean::with_failing_passes(0..usize::MAX, || filled_regions(shapes, DEFAULT_PRECISION, None));
        assert_eq!(lost, (vec![], Err(PathOpsError::Degenerate)));
    }
}

/// When the contour passes of the filled areas fail, the regions come from the planar map.
#[cfg(test)]
#[test]
fn regions_whose_contour_passes_failed_come_from_the_map() {
    let square = |x: f64| Shape::new(craft_geom::shapes::rectangle(kurbo::Rect::new(x, 0.0, x + 10.0, 10.0)), FillRule::NonZero, 0);
    let shapes = [square(0.0), square(5.0)];
    let covers = |arrangement: &BuilderArrangement| {
        let mut covers: Vec<_> = arrangement.regions.iter().map(|r| r.sources.clone()).collect();
        covers.sort();
        covers
    };
    let (lost, outcome, filled) = crate::boolean::with_failing_passes(0..usize::MAX, || builder_capped(&shapes, false, 0.0, DEFAULT_PRECISION, true));
    assert_eq!((outcome, filled), (Ok(()), None));
    assert_eq!(covers(&lost), [vec![0], vec![0, 1], vec![1]]);
}

/// The map is the same with and without its sweep, which is kept only for the callers that take it.
#[cfg(test)]
#[test]
fn the_sweep_of_a_map_is_kept_when_asked_for() {
    let square = |x: f64| Shape::new(craft_geom::shapes::rectangle(kurbo::Rect::new(x, 0.0, x + 10.0, 10.0)), FillRule::NonZero, 0);
    let shapes = [square(0.0), square(5.0)];
    let [with, without] = [true, false].map(|keep| mixed_line_arrangement(&shapes, true, GapSearchReport::default(), keep));
    assert_eq!(with.0, without.0);
    assert!(with.2.arr.is_some() && without.2.arr.is_none());
}

/// Does `sp`, closed as a fill closes it ([`SubPath::closed_for_fill`]), enclose an area (rather
/// than retrace itself)? A caller that wants the open subpaths of a filled path to bound Shape Builder
/// regions closes those that do that way. A path that crosses itself, such as a bow tie or an S
/// curve, encloses its lobes also when their signed areas cancel. One that cannot be measured counts
/// as enclosing none, so it stays open and the other shapes keep their regions.
pub fn encloses_area(sp: &SubPath) -> bool {
    let closed = sp.closed_for_fill();
    let mut bp = BezPath::new();
    closed.to_bezpath_into(&mut bp);
    let size = bp.bounding_box().size();
    let least = 1e-9 * (size.width * size.width + size.height * size.height);
    if signed_area(&bp).abs() > least {
        return true;
    }
    // Most paths without a signed area run along one straight line, which needs no sweep.
    !on_one_line(&closed) && crate::try_area(&PathData::single(closed), FillRule::NonZero).is_ok_and(|area| area > least)
}

/// Do the anchors and handles of `sp` all lie on one straight line, but for rounding? What a path this near a
/// line encloses is far below the least area [`encloses_area`] counts.
fn on_one_line(sp: &SubPath) -> bool {
    let Some(from) = sp.anchors.first().map(|a| a.p) else { return true };
    let points = || sp.anchors.iter().flat_map(|a| [a.p, a.h_in, a.h_out]).map(|p| p - from);
    let along = points().max_by(|a, b| a.hypot2().total_cmp(&b.hypot2())).unwrap_or_default();
    points().all(|v| v.cross(along).abs() <= 1e-12 * along.hypot2())
}

/// `path` without `piece`, a run along one of its subpaths between two points (a Shape Builder
/// edge): a closed subpath opens there, an open one splits in two (or loses an end), and a piece
/// that runs all the way round takes its subpath. Where the subpath crosses itself, only the pass
/// the piece runs along goes, so the loop of one curve can be cut out of it. With `fill_closes`, open subpaths that enclose an
/// area ([`encloses_area`]) run on round an invisible, straight closing edge, as the Shape Builder
/// sees a filled path: a piece may run over it, and it never comes back as a visible segment. Where
/// several subpaths pass the middle of the piece, it is cut from the nearest one that it lies on from
/// end to end. None when it lies on none of them within `tol`.
pub fn cut_out(path: &PathData, piece: &SubPath, fill_closes: bool, tol: f64) -> Option<PathData> {
    let n = piece.segment_count();
    if n == 0 {
        return None;
    }
    // A point well inside the piece: the middle of its longest segment.
    let arclen = |k: usize| kurbo::ParamCurveArclen::arclen(&piece.segment(k), 1e-3);
    let mid = (0..n).map(|k| (arclen(k), k)).max_by(|x, y| x.0.total_cmp(&y.0)).map(|(_, k)| piece.segment(k).eval(0.5))?;
    let a = piece.anchors.first()?.p;
    let b = if piece.closed { a } else { piece.anchors.last()?.p };
    let mut bp = BezPath::new();
    piece.to_bezpath_into(&mut bp);
    let length = bp.perimeter(1e-6);
    if length <= tol {
        // A speck (where paths touch): there's nothing to cut.
        return None;
    }
    // Each subpath as the piece may run along it: round its closing edge when it has one.
    let mid_on = |g: &SubPath| nearest_u(g, mid).filter(|(_, d)| *d <= tol);
    let mut near: Vec<(usize, SubPath, f64, f64)> = path
        .subpaths
        .iter()
        .enumerate()
        .filter_map(|(i, sp)| {
            let mut g = if fill_closes { sp.closed_for_fill() } else { sp.clone() };
            let mut at = mid_on(&g)?;
            // Only a subpath the piece may lie on is measured: that can take a sweep.
            if !sp.closed && fill_closes && !encloses_area(sp) {
                g = sp.clone();
                at = mid_on(&g)?;
            }
            Some((i, g, at.0, at.1))
        })
        .collect();
    near.sort_by(|x, y| x.3.total_cmp(&y.3));
    if near.is_empty() {
        return None;
    }
    // A closed piece of one curve has a closing segment with no length.
    let long = |k: &usize| arclen(*k) > 1e-9;
    let long = [(0..n).find(long)?, (0..n).rev().find(long)?];
    let wanted = CutPiece { piece, ends: [a, b], mid, long, length, index: segment_index(piece), tol };
    let (si, geom, (before, on)) = near.into_iter().enumerate().find_map(|(nth, (i, g, u, _))| {
        // The curves of the piece are refit, so it can be a little farther from the nearest one. Another one must be
        // the piece, not a path that runs beside it.
        let run = wanted.run_on(&g, u, if nth == 0 { 2.0 * tol } else { tol })?;
        Some((i, g, run))
    })?;
    let len = geom.segment_count() as f64;
    let real = path.subpaths.get(si)?.segment_count() as f64;
    // The parameter spans of `geom` that stay (unrolled past the end of a ring).
    let keep: Vec<(f64, f64)> = if geom.closed {
        // What stays runs on round from the piece's far end. A piece that goes all the way round
        // leaves nothing.
        let start = (before + on).rem_euclid(len);
        let rest = len - on;
        if rest <= 1e-9 {
            Vec::new()
        } else {
            // Where the ring closes with an invisible edge (`real..len`), what stays stops at it.
            let parts: &[(f64, f64)] = if real >= len { &[(0.0, 2.0 * len)] } else { &[(0.0, real), (len, len + real)] };
            parts.iter().map(|&(lo, hi)| (start.max(lo), (start + rest).min(hi))).filter(|(x, y)| y - x > 1e-9).collect()
        }
    } else {
        [(0.0, before), (before + on, len)].into_iter().filter(|(x, y)| y - x > 1e-9).collect()
    };
    let mut subpaths: Vec<SubPath> = path.subpaths.iter().take(si).cloned().collect();
    // A closing segment with no length is nothing to keep.
    let has_length = |sp: &SubPath| (0..sp.segment_count()).any(|k| kurbo::ParamCurveArclen::arclen(&sp.segment(k), 1e-3) > 1e-9);
    subpaths.extend(keep.into_iter().filter_map(|(u0, u1)| span(&geom, u0, u1)).filter(has_length).map(|sp| snap_ends(sp, [a, b], tol)));
    subpaths.extend(path.subpaths.iter().skip(si + 1).cloned());
    Some(PathData::new(subpaths))
}

/// The segments of `sp` by the places they cross.
fn segment_index(sp: &SubPath) -> RectIndex<PathSeg> {
    let segs = (0..sp.segment_count()).map(|k| PathSeg::Cubic(sp.segment(k))).map(|seg| (kurbo::Shape::bounding_box(&seg), seg));
    RectIndex::with_footprint(segs.collect(), |r, seg, cell| {
        // The cells of a nearly level or upright run have almost no height or width. A segment
        // crosses few of them along it, so it is cut into 64 pieces at most.
        let footprint = segment_footprint(r, seg, cell.max(r.width().max(r.height()) / 64.0));
        #[cfg(test)]
        super::index::note_work(footprint.len());
        footprint
    })
}

/// The piece that [`cut_out`] looks for on each subpath near it.
struct CutPiece<'a> {
    piece: &'a SubPath,
    ends: [Point; 2],
    /// A point well inside the piece.
    mid: Point,
    /// The first and the last segment with a length.
    long: [usize; 2],
    length: f64,
    /// The segments of `piece`.
    index: RectIndex<PathSeg>,
    tol: f64,
}

impl CutPiece<'_> {
    /// Where the piece runs along `geom`, which passes its middle at the parameter `um`: the parameter
    /// the run starts at, and how far on it ends (at most once round a ring). None when no run of `geom`
    /// lies on the piece, within `reach`, from end to end.
    fn run_on(&self, geom: &SubPath, um: f64, reach: f64) -> Option<(f64, f64)> {
        use kurbo::ParamCurveNearest;
        // Search at most this many other passes through the middle.
        const MAX_PASSES: usize = 16;
        let Self { mid, tol, .. } = *self;
        let ([a, b], [head, tail]) = (self.ends, self.long);
        let len = geom.segment_count() as f64;
        // From a point a little way in from each end of the piece, whose order round `mid` gives the
        // way it runs, on out to the end itself.
        let inner = |k: usize, t: f64| nearest_u(geom, self.piece.segment(k).eval(t)).filter(|(_, d)| *d <= tol).map(|(u, _)| u);
        let fwd = |from: f64, to: f64| if geom.closed { (to - from).rem_euclid(len) } else { to - from };
        let run = |((p0, i0), (p1, i1)): ((Point, f64), (Point, f64))| {
            let (before, after) = (run_end(geom, p0, i0, false, tol)?, run_end(geom, p1, i1, true, tol)?);
            Some((before, (i0 - before) + fwd(i0, i1) + (after - i1))).filter(|(_, on)| *on >= 0.0)
        };
        for (s, t) in [(0.25, 0.75), (0.1, 0.9), (0.4, 0.6)] {
            let (Some(ia), Some(ib)) = (inner(head, s), inner(tail, t)) else { continue };
            let onward = if geom.closed { fwd(ia, um) <= fwd(ia, ib) } else { ia <= ib };
            let mut ways = [((a, ia), (b, ib)), ((b, ib), (a, ia))];
            if !onward {
                ways.reverse();
            }
            if let Some(found) = ways.into_iter().filter_map(run).find(|&r| self.fits(geom, r, reach)) {
                return Some(found);
            }
        }
        // Search both ways from the middle, including other passes through it.
        // Leave the piece uncut if no run fits within the retracing limit.
        let passes = (0..geom.segment_count())
            .filter(|&k| geom.segment(k).nearest(mid, 1e-9).distance_sq.sqrt() <= tol)
            .take(MAX_PASSES)
            .flat_map(|k| [run_end(geom, mid, k as f64, true, tol), run_end(geom, mid, k as f64 + 1.0, false, tol)])
            .flatten();
        let ways = std::iter::once(um).chain(passes).flat_map(|u| [((a, u), (b, u)), ((b, u), (a, u))]);
        ways.filter_map(run).find(|&r| self.fits(geom, r, reach))
    }

    /// Does the run of `geom` that starts at `from` and goes on for `on` lie on the piece, within `reach`?
    /// Where `geom` touches itself, another run can join the same ends.
    fn fits(&self, geom: &SubPath, (from, on): (f64, f64), reach: f64) -> bool {
        let len = geom.segment_count() as f64;
        let from = if geom.closed { from.rem_euclid(len) } else { from };
        let Some(candidate) = span(geom, from, from + on.min(len)) else { return false };
        let mut bp = BezPath::new();
        candidate.to_bezpath_into(&mut bp);
        let along = bp.perimeter(1e-6);
        // Allow for both endpoint offsets and refitting the curves.
        (along - self.length).abs() <= 2.0 * self.tol + 0.01 * self.length
            && follows(&candidate, &self.index, reach)
            && follows(self.piece, &segment_index(&candidate), reach)
    }
}

/// Are the ends of every segment of `sp`, and three points between them, within `reach` of a segment of `other`?
/// The distance of a cubic from a straight line is a cubic in its parameter too, so with these five places a segment
/// has no room to stray far between two of them.
fn follows(sp: &SubPath, other: &RectIndex<PathSeg>, reach: f64) -> bool {
    use kurbo::ParamCurveNearest;
    let near = |p: Point, reach: f64| other.any_at(p, reach, |seg| seg.nearest(p, 1e-9).distance_sq.sqrt() <= reach);
    // `run_end` finds the ends of a run to 1e-9.
    let is_near_end = |p: Point| near(p, reach + 1e-9);
    let on = |k: usize| {
        let seg = sp.segment(k);
        is_near_end(seg.p0) && is_near_end(seg.p3) && [0.25, 0.5, 0.75].into_iter().all(|t| near(seg.eval(t), reach))
    };
    (0..sp.segment_count()).all(on)
}

/// Where a run along `sp` that ends at `p` ends: the closest parameter on the first pass of `sp`
/// within `tol` of `p` going from `from`, a point of the run, on (`ahead`) or back, unrolled past
/// the ends of a closed `sp`. `sp` passes `p` more than once where it crosses itself. None when it
/// doesn't pass there.
fn run_end(sp: &SubPath, p: Point, from: f64, ahead: bool, tol: f64) -> Option<f64> {
    use kurbo::ParamCurveNearest;
    let n = sp.segment_count() as isize;
    let first = (from.floor() as isize).clamp(0, n - 1);
    let turns = match (sp.closed, ahead) {
        (true, _) => n,
        (false, true) => n - 1 - first,
        (false, false) => first,
    };
    let mut best = None;
    let mut best_distance = f64::INFINITY;
    for step in 0..=turns {
        #[cfg(test)]
        super::index::note_work(1);
        let k = if ahead { first + step } else { first - step };
        let (mut lo, mut hi) = (k as f64, k as f64 + 1.0);
        match (step, ahead) {
            (0, true) => lo = from,
            (0, false) => hi = from,
            // Back on the segment it set out from, up to there.
            (s, true) if s == n => hi = from + n as f64,
            (s, false) if s == n => lo = from - n as f64,
            _ => {}
        }
        let seg = sp.segment(k.rem_euclid(n) as usize);
        // Once a pass is found, continue only across joints within `tol` of `p`.
        if best.is_some() && seg.eval(if ahead { 0.0 } else { 1.0 }).distance(p) > tol {
            break;
        }
        // One curve can pass `p` twice, so look again before each pass found.
        let mut found = None;
        #[expect(clippy::while_float, reason = "each turn but the last takes a pass by `p`, 1e-9 or more, off the stretch")]
        while hi - lo > 1e-12 {
            let near = seg.subsegment(lo - k as f64..hi - k as f64).nearest(p, 1e-9);
            if near.distance_sq.sqrt() > tol {
                break;
            }
            let u = lo + near.t * (hi - lo);
            // A straight segment slows to a stop at its ends, where the parameter found is rough:
            // the joint itself counts when it is as near.
            let joint = u.round();
            let at_joint =
                (u - joint).abs() < 1e-3 && (lo..=hi).contains(&joint) && seg.eval(joint - k as f64).distance(p) <= near.distance_sq.sqrt() + 1e-9;
            let u = if at_joint { joint } else { u };
            found = Some(u);
            let mut step = 1e-9;
            let clear = |u: f64| seg.eval(u - k as f64).distance(p) > 2.0 * tol;
            if ahead {
                while u - step > lo && !clear(u - step) {
                    step *= 2.0;
                }
                hi = u - step;
            } else {
                while u + step < hi && !clear(u + step) {
                    step *= 2.0;
                }
                lo = u + step;
            }
        }
        // Follow the first pass across adjacent segments while they get closer to `p`.
        if let Some(u) = found {
            let distance = seg.eval(u - k as f64).distance(p);
            if distance >= best_distance {
                // Two anchors at one place: the pass goes on after the segment between them.
                if kurbo::ParamCurveArclen::arclen(&seg, 1e-3) <= 1e-9 {
                    continue;
                }
                break;
            }
            best = Some(u);
            best_distance = distance;
        } else if best.is_some() {
            break;
        }
    }
    best
}

/// The run of `piece` (a Shape Builder edge or line piece) around the point of it nearest `at`,
/// from the nearest of `stops` before that point to the nearest after it, open. Stops are the
/// points within `tol` of the piece, such as the anchors of the path it lies on; an open piece's
/// own ends bound the run where no stop comes first. None when the piece has no segments, or when
/// it is closed and fewer than two different stops lie on it (the run would be all of it).
pub fn run_around(piece: &SubPath, stops: &[Point], at: Point, tol: f64) -> Option<SubPath> {
    let n = piece.segment_count();
    if n == 0 {
        return None;
    }
    let len = n as f64;
    let (u, _) = nearest_u(piece, at)?;
    // The stops by x, so that each segment measures only the stops within its bounds.
    let mut by_x: Vec<Point> = stops.iter().copied().filter(|s| s.x.is_finite() && s.y.is_finite()).collect();
    by_x.sort_by(|a, b| a.x.total_cmp(&b.x));
    // A folded piece can pass the same stop on many segments. Its distance to the whole piece
    // stays the same throughout this walk, so measure each reached stop only once.
    let mut nearest_distances = vec![None; by_x.len()];
    // The nearest stop in the search direction within `tol` of segment `j` whose nearest
    // point on the whole piece lies on it (a ring's segments repeat past either end, `len` apart).
    let mut on = |j: isize, bound: f64, before: bool| -> Option<f64> {
        use kurbo::ParamCurveNearest;
        let seg = piece.segment(j.rem_euclid(n as isize) as usize);
        let b = kurbo::Shape::bounding_box(&seg).inflate(tol, tol);
        let first = by_x.partition_point(|s| s.x < b.x0);
        let near = by_x.get(first..).unwrap_or_default();
        let positions =
            near.iter().enumerate().take_while(|(_, s)| s.x <= b.x1).filter(|(_, s)| s.y >= b.y0 && s.y <= b.y1).filter_map(|(offset, s)| {
                let m = seg.nearest(*s, 1e-9);
                let d = m.distance_sq.sqrt();
                (d <= tol
                    && nearest_distances[first + offset]
                        .get_or_insert_with(|| nearest_u(piece, *s).map(|(_, distance)| distance))
                        .is_some_and(|distance| d <= distance + 1e-9))
                .then_some(j as f64 + m.t)
            });
        if before { positions.filter(|&x| x <= bound).max_by(f64::total_cmp) } else { positions.filter(|&x| x > bound).min_by(f64::total_cmp) }
    };
    // From the segment under `at`, the walk goes back to the nearest stop at or before it and on
    // to the nearest stop after it; an open piece's ends bound it.
    let k0 = (u.floor().max(0.0) as isize).min(n as isize - 1);
    let (first, last) = if piece.closed { (k0 - n as isize, k0 + n as isize) } else { (0, n as isize - 1) };
    let lo = (first..=k0).rev().find_map(|j| on(j, u, true));
    let lo = match lo {
        Some(lo) => lo,
        None if !piece.closed => 0.0,
        None => return None,
    };
    let after = u.max(lo + 1e-9);
    let hi = (k0..=last).find_map(|j| on(j, after, false));
    let hi = match hi {
        Some(hi) => hi,
        None if !piece.closed => len,
        None => return None,
    };
    // On a ring, a lone stop would make the run all of it.
    if piece.closed && hi - lo >= len - 1e-9 {
        return None;
    }
    // A run that passes the ring's start begins before its end and is unrolled past it.
    let (lo, hi) = if lo < 0.0 { (lo + len, hi + len) } else { (lo, hi) };
    let run = span(piece, lo, hi)?;
    // The run's ends go exactly on the stops they end at.
    let stop_at =
        |q: Point| stops.iter().copied().filter(|s| s.distance(q) <= tol).min_by(|a, b| a.distance(q).total_cmp(&b.distance(q))).unwrap_or(q);
    let ends = [run.anchors.first()?.p, run.anchors.last()?.p].map(stop_at);
    Some(snap_ends(run, ends, tol))
}

/// The point of `sp` nearest `p`, as a parameter `segment + t`, with its distance.
fn nearest_u(sp: &SubPath, p: Point) -> Option<(f64, f64)> {
    use kurbo::ParamCurveNearest;
    #[cfg(test)]
    super::index::note_work(sp.segment_count());
    (0..sp.segment_count())
        .map(|k| {
            let n = sp.segment(k).nearest(p, 1e-9);
            (k as f64 + n.t, n.distance_sq.sqrt())
        })
        .min_by(|x, y| x.1.total_cmp(&y.1))
}

/// `sp` with its end anchors within `tol` of one of `to` put exactly on it (where the planar map
/// put the junction a piece ends at), handles moving with them.
fn snap_ends(mut sp: SubPath, to: [Point; 2], tol: f64) -> SubPath {
    let last = sp.anchors.len().saturating_sub(1);
    for i in [0, last] {
        if let Some(an) = sp.anchors.get_mut(i)
            && let Some(q) = to.iter().find(|q| q.distance(an.p) <= tol)
        {
            let d = *q - an.p;
            an.p = *q;
            an.h_in += d;
            an.h_out += d;
        }
    }
    sp
}

/// The run of `sp` from parameter `u0` to `u1` (`u0 < u1`, unrolled past the end of a closed one),
/// open ([`slice`]). A part of a segment that is only rounding, before the first anchor or past the
/// last, is left out. None when the run has no length.
pub(super) fn span(sp: &SubPath, u0: f64, u1: f64) -> Option<SubPath> {
    if !(u0.is_finite() && u1.is_finite()) {
        return None;
    }
    let u0 = if u0.ceil() - u0 <= 1e-12 { u0.ceil() } else { u0 };
    let u1 = if u1 - u1.floor() <= 1e-12 { u1.floor() } else { u1 };
    let run = slice(sp, (u0.clamp(0.0, f64::MAX), u1));
    (run.segment_count() > 0).then_some(run)
}
