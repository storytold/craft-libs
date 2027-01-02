//! Object → Path commands: Simplify, Smooth, Remove redundant points, Add Anchor Points, Average,
//! Join, Split Into Grid.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

use craft_geom::path::measured_arclen;
use craft_geom::{Anchor, AnchorKind, Anchors, PathData, SubPath};
use kurbo::{CubicBez, Line, ParamCurve, ParamCurveNearest, PathSeg, Point, Rect, Vec2};

use crate::addons::pathtools::loop_ends;
use crate::boolean::{Seg, segs_to_subpath};
use crate::fit::{
    end_tangent, fit_cubics_with_origin, fit_single, fit_single_from, is_straight, largest_second_difference, sample, start_tangent, unit,
};

/// Options for [`simplify_with`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SimplifyOptions {
    /// Maximum distance (document points) between the original and simplified path.
    pub tolerance: f64,
    /// Anchors where the path turns by more than this many degrees stay corners.
    pub corner_angle_deg: f64,
    /// Produce only straight segments ("Convert to Straight Lines").
    pub straight_lines: bool,
    /// How far (points, the spread of a Gaussian along the path) the path is smoothed before it is
    /// refitted, so that bumps and jags come out as one curve ([`smooth_level`]); 0 for none.
    pub smooth: f64,
    /// With [`smooth`](Self::smooth), refit each stretch fitted as one piece (between corners) within
    /// twice the farthest the smoothing moved any of its points when that is less than `tolerance`, and
    /// never within less than a tenth of `tolerance`. A stretch that smoothing barely moves anywhere
    /// keeps its shape. The limit is the same along the whole stretch, so where smoothing moves some of
    /// its points far, all of it is refitted within up to `tolerance`, as without this option.
    pub smooth_moved_only: bool,
    /// With [`smooth`](Self::smooth), the curve at an open subpath's first anchor leaves it along the
    /// direction of the smoothed path over the 3 spreads next to it rather than along its first
    /// segment. The anchor stays where it is. A closed subpath has no such end, and [`simplify_part`]
    /// ignores this.
    pub free_start: bool,
    /// [`free_start`](Self::free_start) for an open subpath's last anchor.
    pub free_end: bool,
}

impl Default for SimplifyOptions {
    fn default() -> Self {
        Self {
            tolerance: 0.5,
            corner_angle_deg: 30.0,
            straight_lines: false,
            smooth: 0.0,
            smooth_moved_only: false,
            free_start: false,
            free_end: false,
        }
    }
}

/// The least share of the tolerance that [`SimplifyOptions::smooth_moved_only`] refits within.
const SMOOTH_MOVED_FLOOR: f64 = 0.1;

/// Simplify with the default corner threshold (30°).
pub fn simplify(path: &PathData, tolerance: f64) -> PathData {
    simplify_with(path, &SimplifyOptions { tolerance, ..Default::default() })
}

/// The Simplify slider's level for a tolerance of 1 pt, the middle of its scale.
pub const SIMPLIFY_LEVEL: f64 = 50.0;

/// The tolerance (points) of Simplify slider level `level`, from 0 (the fewest anchor points) to
/// 100 (the closest to the original): 1 pt at [`SIMPLIFY_LEVEL`], doubled for every 10 levels below
/// it and halved for every 10 above, so level 0 is 32 pt and level 100 is 1/32 pt. A level outside
/// 0..=100 counts as the nearer end, and one that is not a number counts as [`SIMPLIFY_LEVEL`].
pub fn simplify_level_tolerance(level: f64) -> f64 {
    let level = if level.is_finite() { level.clamp(0.0, 100.0) } else { SIMPLIFY_LEVEL };
    ((SIMPLIFY_LEVEL - level) / 10.0).exp2()
}

/// Auto-Simplify's level for paths whose bounds are `size` points on their longer side: the lowest
/// whole level whose tolerance ([`simplify_level_tolerance`]) is at most 1/400 of `size`. It returns
/// level 100 for a size of 0 or one that is not a number, and for a size under 12.5 pt, where no
/// level is that close.
pub fn auto_simplify_level(size: f64) -> f64 {
    let target = size / 400.0;
    if !(target.is_finite() && target > 0.0) {
        return 100.0;
    }
    (SIMPLIFY_LEVEL - 10.0 * target.log2()).ceil().clamp(0.0, 100.0)
}

/// Simplify never adds anchors: keep whichever subpath is smaller.
fn no_worse(original: &SubPath, fitted: SubPath) -> SubPath {
    if fitted.anchors.len() > original.anchors.len() { original.clone() } else { fitted }
}

fn subpath_segs(sp: &SubPath) -> Vec<Seg> {
    (0..sp.segment_count()).map(|i| Seg { c: sp.segment(i), line: sp.segment_is_line(i) }).collect()
}

fn turn_deg(a: &Seg, b: &Seg) -> f64 {
    let d = end_tangent(&a.c).dot(start_tangent(&b.c)).clamp(-1.0, 1.0);
    d.acos().to_degrees()
}

/// Least-squares Bézier refit of every subpath, keeping corners sharper than the threshold. A closed
/// subpath starts where it did: at its first anchor when the refit keeps an anchor there, otherwise
/// at a new anchor split into the refit at its point nearest there when the refit still has fewer
/// anchors than the subpath with that one, and otherwise at the refit's anchor nearest there.
pub fn simplify_with(path: &PathData, opts: &SimplifyOptions) -> PathData {
    PathData::new(path.subpaths.iter().filter_map(|sp| simplify_subpath(sp, opts, 0.0, None)).collect())
}

/// Refit whole subpaths with the surviving anchors' original indices.
pub fn simplify_with_origin(path: &PathData, opts: &SimplifyOptions) -> SimplifiedPart {
    let mut out = SimplifiedPart { path: PathData::default(), segments: BTreeSet::new(), anchors: BTreeMap::new() };
    for (si, sp) in path.subpaths.iter().enumerate() {
        if let Some((fit, kept)) = simplify_subpath_with_origin(sp, opts, 0.0) {
            let ni = out.path.subpaths.len();
            out.anchors.extend(kept.into_iter().map(|(old, new)| ((si, old), (ni, new))));
            out.segments.extend((0..fit.segment_count()).map(|seg| (ni, seg)));
            out.path.subpaths.push(fit);
        }
    }
    out
}

fn simplify_subpath_with_origin(sp: &SubPath, opts: &SimplifyOptions, flow: f64) -> Option<(SubPath, BTreeMap<usize, usize>)> {
    let mut kept = BTreeMap::new();
    let fit = simplify_subpath(sp, opts, flow, Some(&mut kept))?;
    Some((fit, kept))
}

fn simplify_subpath(sp: &SubPath, opts: &SimplifyOptions, flow: f64, mut kept: Option<&mut BTreeMap<usize, usize>>) -> Option<SubPath> {
    let fit = refit_subpath(sp, opts, flow, kept.as_deref_mut())?;
    if fit == *sp {
        if let Some(kept) = kept {
            *kept = (0..sp.anchors.len()).map(|i| (i, i)).collect();
        }
        return Some(fit);
    }
    let n = fit.anchors.len();
    let (out, cut, first) = keep_start(fit, sp, 0..n);
    let Some(kept) = kept else { return Some(out) };
    let len = out.anchors.len();
    *kept = std::mem::take(kept)
        .into_iter()
        .filter_map(|(old, i)| {
            let i = i + usize::from(cut.is_some_and(|c| i > c));
            (len > 0).then(|| (old, (i + len - first) % len))
        })
        .collect();
    // Map the original start to the restored start when no surviving anchor owns it.
    if sp.closed
        && !kept.contains_key(&0)
        && !kept.values().any(|&new| new == 0)
        && sp.anchors.first().zip(out.anchors.first()).is_some_and(|(old, new)| old.p.distance(new.p) <= 1e-9)
    {
        kept.insert(0, 0);
    }
    // Reserve an open subpath's endpoints for its original first and last anchors, where they stay.
    if !sp.closed
        && let Some((old_last, new_last)) = sp.anchors.len().checked_sub(1).zip(len.checked_sub(1))
    {
        for (old, new) in [(0, 0), (old_last, new_last)] {
            if sp.anchors.get(old).zip(out.anchors.get(new)).is_some_and(|(a, b)| a.p == b.p) {
                kept.retain(|_, at| *at != new);
                kept.insert(old, new);
            }
        }
    }
    Some(out)
}

/// Distance (points) from an anchor within which a closed path restarted by [`start_nearest`]
/// starts at that anchor instead of at a new one split in beside it.
pub const START_SNAP: f64 = 1e-3;

/// Distance (points) within which two points of a closed path count as equally near its old start.
const START_TIE: f64 = 1e-6;

/// Distance (points) within which two places on the old path count as equally near one point: about
/// how far off the nearest points found on a path that crosses itself there can be.
const START_LEVEL: f64 = 1e-9;

/// Parameter tolerance at the loop split, allowing for nearest-point accuracy and rounding.
const VISIT_SPLIT_TOL: f64 = 2e-9;

/// How far past the middle of a loop a second search for its other branch begins, as a part of the
/// loop's parameter range. From a point on the axis of a mirrored loop, the distance has a critical
/// point at the middle itself, and the root finder can miss the nearest point of a curve that ends there.
const VISIT_SPLIT_GAP: f64 = 1e-5;

/// A place on a closed path: a segment index and a parameter on that segment.
type Place = (usize, f64);

/// The unit directions in which a path arrives at a place and leaves it.
type Pass = [Vec2; 2];

/// A place on the old path with its distance and directions.
struct KnownPlace {
    distance: f64,
    at: Place,
    pass: Pass,
}

/// The coordinates of both directions of a pass.
fn pass_axes(pass: &Pass) -> [f64; 4] {
    [pass[0].x, pass[0].y, pass[1].x, pass[1].y]
}

/// Places ordered so that those passed much like a given pass are found without a look at the others,
/// also where many share the direction in which they are left or reached.
struct Places {
    /// Halved again and again along the coordinate of [`pass_axes`] that differs most.
    list: Vec<KnownPlace>,
    /// That coordinate and its value at the first place of the second half, at the index of that place
    /// in `list`. No two halvings share an index.
    splits: Vec<(usize, f64)>,
}

impl Places {
    fn new(mut list: Vec<KnownPlace>) -> Self {
        let mut splits = vec![(0, 0.0); list.len()];
        halve(&mut list, &mut splits);
        Self { list, splits }
    }
}

/// Orders `places` for [`Places`].
fn halve(places: &mut [KnownPlace], splits: &mut [(usize, f64)]) {
    if places.len() < 2 {
        return;
    }
    let (mut least, mut most) = ([f64::INFINITY; 4], [f64::NEG_INFINITY; 4]);
    for place in &*places {
        for ((least, most), x) in least.iter_mut().zip(&mut most).zip(pass_axes(&place.pass)) {
            (*least, *most) = (least.min(x), most.max(x));
        }
    }
    let axis = (0..4).max_by(|&a, &b| (most[a] - least[a]).total_cmp(&(most[b] - least[b]))).unwrap_or(0);
    let middle = places.len() / 2;
    let value = |place: &KnownPlace| pass_axes(&place.pass)[axis];
    let at = value(places.select_nth_unstable_by(middle, |a, b| value(a).total_cmp(&value(b))).1);
    splits[middle] = (axis, at);
    let ((before, after), (splits_before, splits_after)) = (places.split_at_mut(middle), splits.split_at_mut(middle));
    halve(before, splits_before);
    halve(after, splits_after);
}

/// The point of `c` nearest `p` as (distance, parameter), when both are finite.
fn nearest_on(c: CubicBez, p: Point) -> Option<(f64, f64)> {
    let hit = crate::planar::nearest_for(&PathSeg::Cubic(c), p, START_LEVEL);
    (hit.distance_sq.is_finite() && hit.t.is_finite()).then(|| (hit.distance_sq.sqrt(), hit.t))
}

/// The visits of `c` nearest `p` as (distance, parameter), in order: two when `c` loops over itself
/// and both of its branches come within [`START_TIE`] of the least distance to `p`.
fn visits(c: CubicBez, p: Point) -> impl Iterator<Item = (f64, f64)> {
    let near = nearest_on(c, p);
    let again = near.and_then(|(d, t)| {
        // The middle of the loop is where one branch becomes the other.
        let (s, u) = loop_ends(&c)?;
        let (middle, gap) = (f64::midpoint(s, u), (u - s) * VISIT_SPLIT_GAP);
        let visit_beyond = |split: f64| {
            if !(0.0 < split && split < 1.0) {
                return None;
            }
            let (from, to) = if t < middle { (split, 1.0) } else { (0.0, split) };
            let (away, part) = nearest_on(c.subsegment(from..to), p)?;
            let other = from + (to - from) * part;
            // At the split itself the other branch only leads away from the visit found.
            ((other - split).abs() > VISIT_SPLIT_TOL && away <= d + START_TIE).then_some((away, other))
        };
        // From the middle on, a visit right beside it counts too.
        let past = if t < middle { middle + gap } else { middle - gap };
        [middle, past].into_iter().filter_map(visit_beyond).min_by(|a, b| a.0.total_cmp(&b.0))
    });
    let swapped = near.zip(again).is_some_and(|(near, again)| again.1 < near.1);
    let order = if swapped { [again, near] } else { [near, again] };
    order.into_iter().flatten()
}

/// How the closed `sp` passes the point at `t` on its segment `i`. Within [`START_TIE`] of an end of
/// the segment, the next segment there that is not a single point gives the other direction, among the
/// [`MAX_POINTS_PASSED`] next to it.
fn pass_at(sp: &SubPath, (i, t): Place) -> Pass {
    #[cfg(test)]
    tests::count_passes();
    let n = sp.anchors.len();
    let c = sp.segment(i);
    let at = c.eval(t);
    // The first segment from `i` on, forward or backward, that has a direction.
    let run = |from: usize, step: usize| {
        let mut segments = (0..n.min(MAX_POINTS_PASSED)).map(|k| sp.segment((from + k * step) % n));
        segments.find(|c| [c.p1, c.p2, c.p3].iter().any(|p| unit(*p - c.p0).is_some())).unwrap_or(c)
    };
    if at.distance(c.p0) <= START_TIE {
        [end_tangent(&run(i + n - 1, n - 1)), start_tangent(&run(i, 1))]
    } else if at.distance(c.p3) <= START_TIE {
        [end_tangent(&c), start_tangent(&run(i + 1, 1))]
    } else {
        [end_tangent(&c.subsegment(0.0..t)), start_tangent(&c.subsegment(t..1.0))]
    }
}

/// The places of the closed `orig` within [`START_TIE`] of the least distance to `p`. Of places passed
/// alike at the same distance, only the first along the path is kept.
fn places_along(orig: &SubPath, p: Point) -> Places {
    #[cfg(test)]
    tests::count_places();
    let hits: Vec<(f64, Place)> = (0..orig.anchors.len()).flat_map(|j| visits(orig.segment(j), p).map(move |(d, t)| (d, (j, t)))).collect();
    let least = hits.iter().map(|(d, _)| *d).fold(f64::INFINITY, f64::min);
    let mut seen = HashSet::new();
    let places = hits
        .into_iter()
        .filter(|(d, _)| *d <= least + START_TIE)
        .map(|(distance, at)| KnownPlace { distance, at, pass: pass_at(orig, at) })
        .filter(|place| seen.insert((place.distance.to_bits(), pass_bits(&place.pass))));
    Places::new(places.collect())
}

/// The most places on the old path that [`earliest_nearest`] keeps for the points it looked for, unless
/// one point has more.
const MAX_PLACES_KEPT: usize = if cfg!(test) { 1 << 10 } else { 1 << 16 };

/// The most segments [`pass_at`] looks through for one that is not a single point.
const MAX_POINTS_PASSED: usize = 64;

/// The bits of a pass, to look it up by.
fn pass_bits(pass: &Pass) -> [u64; 4] {
    pass_axes(pass).map(f64::to_bits)
}

/// How far apart two passes are: the length of the differences between their unit directions together.
/// For ways that cross at a small angle, that is about the angle, where the cosine hardly changes.
fn pass_distance(a: &Pass, b: &Pass) -> f64 {
    ((a[0] - b[0]).hypot2() + (a[1] - b[1]).hypot2()).sqrt()
}

/// Passes count as equally near another one when their [`pass_distance`]s to it differ by this at
/// most. The rounding of directions stays far below it.
const ALIKE: f64 = 1e-6;

/// Of the places passed most like `pass`, within [`ALIKE`], and then nearest, within [`START_LEVEL`],
/// the first along the path.
fn place_of(places: &Places, pass: &Pass) -> Place {
    let mut matches = Matches { pass, least: f64::INFINITY, found: Vec::new() };
    matches.look_in(&places.list, &places.splits);
    let alike = || matches.found.iter().filter(|(_, apart)| *apart <= matches.least + ALIKE).map(|(p, _)| *p);
    let least = alike().map(|p| p.distance).fold(f64::INFINITY, f64::min);
    let first = |a: &&KnownPlace, b: &&KnownPlace| a.at.0.cmp(&b.at.0).then(a.at.1.total_cmp(&b.at.1));
    alike().filter(|p| p.distance <= least + START_LEVEL).min_by(first).map_or((usize::MAX, f64::INFINITY), |p| p.at)
}

/// The search of [`place_of`].
struct Matches<'a> {
    pass: &'a Pass,
    /// The least [`pass_distance`] found so far.
    least: f64,
    /// Places with that distance, and those that were within [`ALIKE`] of the least one when found.
    found: Vec<(&'a KnownPlace, f64)>,
}

impl<'a> Matches<'a> {
    /// Looks in a part of [`Places`], first in the half where `pass` lies. No place in the other half is
    /// nearer than the split between them.
    fn look_in(&mut self, places: &'a [KnownPlace], splits: &[(usize, f64)]) {
        if let [place] = places {
            #[cfg(test)]
            tests::count_matches(1);
            let apart = pass_distance(&place.pass, self.pass);
            self.least = self.least.min(apart);
            if apart <= self.least + ALIKE {
                self.found.push((place, apart));
            }
        } else if !places.is_empty() {
            let middle = places.len() / 2;
            let (axis, at) = splits[middle];
            let past = pass_axes(self.pass)[axis] - at;
            let ((before, after), (splits_before, splits_after)) = (places.split_at(middle), splits.split_at(middle));
            let (near, far) =
                if past < 0.0 { ((before, splits_before), (after, splits_after)) } else { ((after, splits_after), (before, splits_before)) };
            self.look_in(near.0, near.1);
            // With room for the rounding of the lengths.
            if past.abs() <= self.least + ALIKE + 8.0 * f64::EPSILON {
                self.look_in(far.0, far.1);
            }
        }
    }
}

/// Of the candidates (distance, point, value), the value of the nearest, with a finite distance: of
/// those within [`START_TIE`] of each other, the one that is earliest along `orig` from its first
/// anchor, then the first given. Only a tie asks `pass` how the path passes a candidate's point. A
/// distinct point is looked for along `orig` once while the places kept stay within
/// [`MAX_PLACES_KEPT`].
fn earliest_nearest<T>(candidates: impl IntoIterator<Item = (f64, Point, T)>, pass: impl Fn(&T) -> Pass, orig: &SubPath) -> Option<T> {
    earliest_nearest_within(candidates, pass, orig, MAX_PLACE_WORK)
}

/// The most segments [`earliest_nearest`] may search to look for points along `orig`, over all the points it looks
/// for. Looking for a point searches every segment of `orig`: a start tied with a few anchors costs a few hundred.
const MAX_PLACE_WORK: usize = 1 << 24;

/// [`earliest_nearest`] with the segments it may search given.
fn earliest_nearest_within<T>(
    candidates: impl IntoIterator<Item = (f64, Point, T)>,
    pass: impl Fn(&T) -> Pass,
    orig: &SubPath,
    max_work: usize,
) -> Option<T> {
    // (distance, place along `orig` once a tie needs it, point, value)
    type Best<T> = (f64, Option<Place>, Point, T);
    let mut best: Option<Best<T>> = None;
    // Places along `orig` by the bits of the point, so many ties at one point search `orig` once,
    // and each point's match by the bits of the pass, so a path that repeats itself matches once.
    // Each search goes through every segment of `orig`, and equally near points can be as many as
    // the segments (a star round its start), so the searches have a budget: a tie past it is not
    // placed, and the point first given stays.
    let mut near: HashMap<[u64; 2], Places> = HashMap::new();
    let mut placed: HashMap<([u64; 2], [u64; 4]), Place> = HashMap::new();
    let mut kept = 0;
    let mut left = max_work;
    let mut place = |p: Point, pass: &Pass| -> Option<Place> {
        let at = [p.x.to_bits(), p.y.to_bits()];
        let key = (at, pass_bits(pass));
        if let Some(found) = placed.get(&key) {
            return Some(*found);
        }
        if !near.contains_key(&at) {
            left = left.checked_sub(orig.anchors.len().max(1))?;
            let places = places_along(orig, p);
            // Where thousands of ways run side by side, each point is near all of them.
            if kept + places.list.len() > MAX_PLACES_KEPT {
                near.clear();
                kept = 0;
            }
            kept += places.list.len();
            near.insert(at, places);
        }
        let found = place_of(near.get(&at)?, pass);
        placed.insert(key, found);
        Some(found)
    };
    for (d, p, x) in candidates {
        if !d.is_finite() {
            continue;
        }
        match &mut best {
            None => best = Some((d, None, p, x)),
            Some((bd, bplace, bp, bx)) if (d - *bd).abs() <= START_TIE => {
                let Some(held) = bplace.or_else(|| place(*bp, &pass(bx))) else { continue };
                *bplace = Some(held);
                let Some(at) = place(p, &pass(&x)) else { continue };
                if at.0 < held.0 || (at.0 == held.0 && at.1 < held.1) {
                    best = Some((d, Some(at), p, x));
                }
            }
            Some((bd, ..)) if d < *bd => best = Some((d, None, p, x)),
            Some(_) => {}
        }
    }
    best.map(|(.., x)| x)
}

/// The closed `sp` started at the point on it nearest `start`: at an anchor within [`START_SNAP`] of
/// `start` when it has one, even where a segment crosses the path there, otherwise at the anchor at
/// that point or at a new anchor split into the segment there, which leaves the outline as it is. Of
/// points equally near `start`, the one earliest along `orig` (the path before it was refitted) from
/// its first anchor is used, then the first in `sp`'s order. Where `sp` crosses itself at `start`,
/// that is the first of its ways through the crossing, told apart by their directions. An open `sp`,
/// or one with no segment or no finite nearest point, is returned as it is.
pub fn start_nearest(sp: SubPath, start: Point, orig: &SubPath) -> SubPath {
    let n = sp.anchors.len();
    start_near(sp, start, orig, true, 0..n).0
}

/// Restart a closed subpath and map anchors through the same split and rotation.
pub fn start_nearest_with_anchors(sp: SubPath, start: Point, orig: &SubPath, anchors: &mut [Option<usize>]) -> SubPath {
    let n = sp.anchors.len();
    let (out, cut, first) = start_near(sp, start, orig, true, 0..n);
    let len = out.anchors.len();
    for anchor in anchors {
        *anchor = anchor.filter(|&i| i < n && len > 0).map(|i| (i + usize::from(cut.is_some_and(|c| i > c)) + len - first) % len);
    }
    out
}

/// [`start_nearest`] on the segments `within` alone, splitting a segment only when `split` is set;
/// otherwise, when no anchor lies at the nearest point, the path starts at the anchor of those
/// segments nearest `start`, with the same tie rule. → (the path, the segment split when one was,
/// where the new start was before the anchors turned).
fn start_near(mut sp: SubPath, start: Point, orig: &SubPath, split: bool, within: Range<usize>) -> (SubPath, Option<usize>, usize) {
    let n = sp.anchors.len();
    if !sp.closed || n < 2 {
        return (sp, None, 0);
    }
    let within = within.start.min(n)..within.end.min(n);
    // The anchors of the segments `within`: each one's first, and the last one's end.
    let anchors = || (within.start..=within.end).map(|j| j % n).map(|j| (sp.anchors[j].p.distance(start), sp.anchors[j].p, j));
    let leaving = |&j: &usize| pass_at(&sp, (j, 0.0));
    // An anchor within [`START_SNAP`] of `start` starts the path, before any segment through there.
    let snapped = if within.is_empty() { None } else { earliest_nearest(anchors().filter(|(d, ..)| *d <= START_SNAP), leaving, orig) };
    if let Some(first) = snapped {
        sp.anchors.rotate_left(first);
        return (sp, None, first);
    }
    let hits = within.clone().flat_map(|i| {
        let c = sp.segment(i);
        visits(c, start).map(move |(d, t)| (d, c.eval(t), (i, t)))
    });
    let Some((i, t)) = earliest_nearest(hits, |&at| pass_at(&sp, at), orig) else { return (sp, None, 0) };
    let c = sp.segment(i);
    let at = c.eval(t);
    let (first, cut) = if at.distance(c.p0) <= START_SNAP {
        (i, None)
    } else if at.distance(c.p3) <= START_SNAP {
        ((i + 1) % n, None)
    } else if split {
        let mid = if sp.segment_is_line(i) {
            Anchor::corner(sp.segment_point(i, t))
        } else {
            let (l, r) = (c.subsegment(0.0..t), c.subsegment(t..1.0));
            sp.anchors[i].h_out = l.p1;
            sp.anchors[(i + 1) % n].h_in = r.p2;
            Anchor::with_handles(at, l.p2, r.p1)
        };
        sp.anchors.insert(i + 1, mid);
        (i + 1, Some(i))
    } else {
        (earliest_nearest(anchors(), leaving, orig).unwrap_or(0), None)
    };
    sp.anchors.rotate_left(first);
    (sp, cut, first)
}

/// The closed refit `fit` of the closed `orig` started where `orig` starts: at its anchor at
/// `orig`'s first anchor, or at a new anchor split in at its point nearest there when it still has
/// fewer anchors than `orig` with that one, or else at its anchor nearest there ([`start_near`]),
/// looking only at the segments `within`. An open `orig` keeps `fit` as it is.
fn keep_start(fit: SubPath, orig: &SubPath, within: Range<usize>) -> (SubPath, Option<usize>, usize) {
    match orig.anchors.first() {
        Some(a) if orig.closed => {
            let split = fit.anchors.len() + 1 < orig.anchors.len();
            start_near(fit, a.p, orig, split, within)
        }
        _ => (fit, None, 0),
    }
}

/// Whether all the points lie on the line from the first point to the farthest one.
fn points_in_line(mut pts: impl Iterator<Item = Point> + Clone) -> bool {
    let Some(a) = pts.clone().next() else { return true };
    let far = pts.clone().map(|p| p - a).map(|v| (v, v.hypot2())).max_by(|a, b| a.1.total_cmp(&b.1)).map_or(Vec2::ZERO, |(v, _)| v);
    let tolerance = 1e-6 * far.hypot();
    pts.all(|p| far.cross(p - a).abs() <= tolerance)
}

/// A subpath refit before the start is put back: a closed subpath whose refit is one segment,
/// or lines that enclose no area, is refitted in two parts, cut at the point farthest from its
/// start, or in three when two still give that. When three parts still give no area, straight lines
/// follow the subpath within the tolerance, and without straight lines it
/// stays as it is, as does one of a single segment. When no lines within the limits on pieces enclose
/// an area, it stays as it is, or with straight lines follows the lines between samples of each
/// curved segment when the limits leave room for lines within the tolerance; one that is all in line
/// keeps the refit.
fn refit_subpath(sp: &SubPath, opts: &SimplifyOptions, flow: f64, kept: Option<&mut BTreeMap<usize, usize>>) -> Option<SubPath> {
    let track = kept.is_some();
    let mut segs = subpath_segs(sp);
    let n = segs.len();
    if n == 0 || sp.closed && n < 2 {
        return Some(sp.clone());
    }
    let closed_opts = SimplifyOptions { free_start: false, free_end: false, ..*opts };
    let opts = if sp.closed { &closed_opts } else { opts };
    let mut rotation = 0;
    if sp.closed {
        // Start the loop at its first corner, so no fit runs across one.
        let k = (0..n).find(|&i| turn_deg(&segs[(i + n - 1) % n], &segs[i]) > opts.corner_angle_deg).unwrap_or(0);
        segs.rotate_left(k);
        rotation = k;
    }
    // A smoothed loop with no corner is fitted along one direction across its start, when no segment
    // stays as it is and the fit has one part. A nearly straight first or last curve becomes a line
    // along its chord, and `no_worse` can return the original subpath, so the start can keep a kink.
    let smoothed = opts.smooth > 0.0 || flow > 0.0;
    let across = if sp.closed && smoothed { unit(end_tangent(&segs[n - 1].c) + start_tangent(&segs[0].c)) } else { None };
    let across = across.filter(|_| (0..n).all(|i| turn_deg(&segs[(i + n - 1) % n], &segs[i]) <= opts.corner_angle_deg));
    let (mut result, mut origin) = simplify_run_with_origin(&segs, opts, MAX_RUN_SAMPLES, across, flow, track)?;
    let flat = |r: &[Seg]| r.len() < 2 || r.iter().all(|s| s.line) && points_in_line(r.iter().map(|s| s.c.p0));
    if sp.closed && flat(&result) {
        // Each segment in two, and the loop cut where they meet: first at the point farthest from its
        // start, then also at the point farthest from the line between those two.
        let halves: Vec<Seg> = segs
            .iter()
            .flat_map(|s| {
                let (a, b) = s.c.subdivide();
                [Seg { c: a, line: s.line }, Seg { c: b, line: s.line }]
            })
            .collect();
        let m = halves.len();
        let at = |i: usize| halves[i].c.p0;
        let farthest = |from: &dyn Fn(Point) -> f64, skip: usize| (1..m).filter(|&i| i != skip).max_by(|&a, &b| from(at(a)).total_cmp(&from(at(b))));
        let p0 = at(0);
        let j = farthest(&|p| p.distance(p0), 0).unwrap_or(m / 2);
        let chord = at(j) - p0;
        let off_chord = |p: Point| if chord.hypot2() > 0.0 { chord.cross(p - p0).abs() } else { p.distance(p0) };
        let k = farthest(&off_chord, j).unwrap_or(m / 2);
        let refit = |cuts: &[usize]| {
            let (mut result, mut origin) = (Vec::new(), BTreeMap::new());
            for w in cuts.windows(2) {
                let (part, kept) = simplify_run_with_origin(&halves[w[0]..w[1]], opts, MAX_RUN_SAMPLES / 3, None, flow, track)?;
                origin.extend(kept.into_iter().filter_map(|(old, new)| {
                    let old = w[0] + old;
                    (old % 2 == 0).then_some((old / 2, result.len() + new))
                }));
                result.extend(part);
            }
            Some((result, origin))
        };
        (result, origin) = refit(&[0, j, m])?;
        if flat(&result) && k != j {
            (result, origin) = refit(&[0, j.min(k), j.max(k), m])?;
        }
        if flat(&result) && !points_in_line(segs.iter().flat_map(|s| [s.c.p0, s.c.p1, s.c.p2])) {
            // Each curved segment split in 2, 4, 8 and so on, up to 1,024 pieces and 65,536 pieces in all
            // with the line segments, until every piece is within the tolerance of the line between its
            // ends and those lines enclose an area: with straight lines they are the result, and without
            // them the loop stays as it is. When no split within those limits encloses an area, the loop
            // stays as it is, or with straight lines each curved segment becomes the lines between its
            // samples, up to `MAX_RUN_RESULT` lines in all with the line segments; when those do not keep
            // some curved segment within the tolerance, the loop stays as it is. A loop whose points are
            // all in line keeps the lines of the refit.
            let near = |c: &CubicBez| [c.p1, c.p2].iter().all(|&p| Line::new(c.p0, c.p3).nearest(p, 1e-9).distance_sq.sqrt() <= opts.tolerance);
            let curved = segs.iter().filter(|s| !s.line).count();
            for k in 1..=10u32 {
                let parts = 1u32 << k;
                if curved.saturating_mul(parts as usize).saturating_add(n - curved) > 1 << 16 {
                    break;
                }
                let at = |i: u32| f64::from(i) / f64::from(parts);
                let mut pieces = Vec::new();
                let mut origins = BTreeMap::new();
                for (old, s) in segs.iter().enumerate() {
                    if track {
                        origins.insert(old, pieces.len());
                    }
                    let count = if s.line { 1 } else { parts };
                    pieces.extend((0..count).map(|i| if s.line { s.c } else { s.c.subsegment(at(i)..at(i + 1)) }));
                }
                let lines: Vec<Seg> = pieces.iter().map(|c| Seg::line(c.p0, c.p3)).collect();
                if pieces.iter().all(near) && !flat(&lines) {
                    if !opts.straight_lines {
                        return Some(sp.clone());
                    }
                    let out = segs_to_subpath(&lines, true)?;
                    record_origins(sp, &out, rotation, origins, kept);
                    return Some(out);
                }
            }
            if !opts.straight_lines {
                return Some(sp.clone());
            }
            let Some(room) = sample_room(curved, n - curved) else {
                return Some(sp.clone());
            };
            let mut lines: Vec<Seg> = Vec::new();
            let mut origins = BTreeMap::new();
            for (old, s) in segs.iter().enumerate() {
                if track {
                    origins.insert(old, lines.len());
                }
                if s.line {
                    lines.push(Seg::line(s.c.p0, s.c.p3));
                    continue;
                }
                let Some(steps) = steps_within(&s.c, opts.tolerance.max(1e-6), room) else {
                    return Some(sp.clone());
                };
                let mut pts = Vec::new();
                sample(&s.c, steps, &mut pts, true);
                lines.extend(pts.windows(2).map(|p| Seg::line(p[0], p[1])));
            }
            let out = segs_to_subpath(&lines, true)?;
            record_origins(sp, &out, rotation, origins, kept);
            return Some(out);
        }
    }
    let s = segs_to_subpath(&result, sp.closed)?;
    let s = if opts.straight_lines || flow > 0.0 { s } else { no_worse(sp, s) };
    record_origins(sp, &s, rotation, origin, kept);
    Some(s)
}

/// Record the source boundaries of a refit, rotating a closed run back to its original indices.
fn record_origins(sp: &SubPath, fit: &SubPath, rotation: usize, origin: BTreeMap<usize, usize>, kept: Option<&mut BTreeMap<usize, usize>>) {
    let Some(kept) = kept else { return };
    let mut used: BTreeSet<usize> = kept.values().copied().collect();
    let mut candidates: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (old, new) in origin {
        let old = (old + rotation) % sp.anchors.len();
        if sp.closed && new == fit.anchors.len() {
            // The outgoing segment's source follows the folded closing endpoint in the candidate list.
            candidates.entry(0).or_default().insert(0, old);
        } else {
            candidates.entry(new).or_default().push(old);
        }
    }
    for (new, sources) in candidates {
        let matches = |old| fit.anchors.get(new).is_some_and(|a| sp.anchors.get(old).is_some_and(|b| a.p == b.p));
        let Some(old) = matching_origin(sources.iter().copied(), matches).or_else(|| sources.first().copied()) else { continue };
        if matches(old) && used.insert(new) {
            kept.insert(old, new);
        }
    }
}

/// Returns the last exact source in run order, which starts the outgoing segment or ends the run.
fn matching_origin(sources: impl IntoIterator<Item = usize>, matches: impl Fn(usize) -> bool) -> Option<usize> {
    sources.into_iter().filter(|&old| matches(old)).last()
}

#[derive(Default)]
struct RunOrigins {
    track: bool,
    anchors: BTreeMap<usize, usize>,
    candidates: BTreeMap<usize, BTreeSet<usize>>,
    last_is_boundary: bool,
}

impl RunOrigins {
    /// Resolves claims against the completed run, whose following segment determines each joint's position.
    fn resolve(self, run: &[Seg], result: &[Seg]) -> BTreeMap<usize, usize> {
        if !self.track {
            return BTreeMap::new();
        }
        let mut winners: BTreeMap<usize, usize> = self.anchors.into_iter().map(|(old, new)| (new, old)).collect();
        for (new, sources) in self.candidates {
            let output = result.get(new).map(|s| s.c.p0).or_else(|| result.last().filter(|_| new == result.len()).map(|s| s.c.p3));
            let matches = |old: usize| {
                let source = run.get(old).map(|s| s.c.p0).or_else(|| run.last().filter(|_| old == run.len()).map(|s| s.c.p3));
                output.is_some() && source == output
            };
            if let Some(old) = matching_origin(sources, matches) {
                winners.insert(new, old);
            }
        }
        winners.into_iter().map(|(new, old)| (old, new)).collect()
    }
}

/// Records all claims and their fallback precedence: boundaries over joint samples, then the first source.
fn record_origin(origin: &mut RunOrigins, old: usize, new: usize, boundary: bool) {
    if !origin.track {
        return;
    }
    if let Some((&previous, &output)) = origin.anchors.last_key_value()
        && output == new
    {
        if previous != old {
            origin.candidates.entry(new).or_default().extend([previous, old]);
        }
        if !boundary || origin.last_is_boundary {
            return;
        }
        origin.anchors.remove(&previous);
    }
    origin.anchors.insert(old, new);
    origin.last_is_boundary = boundary;
}

/// Most lines between samples of each of `curved` segments, so that they and the `kept` line segments
/// make at most [`MAX_RUN_RESULT`] lines, and each has at most [`MAX_SEGMENT_SAMPLES`]. `None` when
/// that leaves no line for some curved segment.
fn sample_room(curved: usize, kept: usize) -> Option<usize> {
    let left = MAX_RUN_RESULT.checked_sub(kept)?;
    if curved > left {
        return None;
    }
    Some((left / curved.max(1)).min(MAX_SEGMENT_SAMPLES))
}

/// How many evenly spaced lines along `c`, at most `room`, follow it: [`sample_steps`] when that
/// fits, or fewer, but never fewer than keep `c` within `tol` of them. `None` when those do not fit
/// in `room`.
fn steps_within(c: &CubicBez, tol: f64, room: usize) -> Option<usize> {
    let need = line_steps(c, tol).max(1);
    (need <= room).then(|| sample_steps(c, tol).min(room).max(need))
}

/// How far a segment may be from the lines between its samples, as a share of the tolerance.
const SAMPLE_GAP: f64 = 0.005;

/// Most samples of one segment. A segment that needs more stays as it is.
const MAX_SEGMENT_SAMPLES: usize = 1 << 16;

/// Most samples of one fit, which limits the memory a fit holds. A run with more is fitted in parts,
/// with an anchor between them.
pub(crate) const MAX_FIT_SAMPLES: usize = 1 << 20;

/// Most samples of one run, which limits its time. The segments after the run reaches this stay as
/// they are.
const MAX_RUN_SAMPLES: usize = 1 << 24;

/// Most segments of the result of one run before its other segments stay as they are, which limits
/// the memory it holds. A fit under way can add up to [`MAX_FIT_SAMPLES`] more.
pub(crate) const MAX_RUN_RESULT: usize = 1 << 21;

/// How many evenly spaced steps along `c` keep it within [`SAMPLE_GAP`] of `tol` from the lines
/// between its samples. Over a step of `1 / m`, a curve stays within `0.75 * s / (m * m)` of the line
/// between its ends, where `s` is its largest second difference. The samples of a straight segment
/// are on its line, so their spacing follows its length and `tol`, up to 256.
pub(crate) fn sample_steps(c: &CubicBez, tol: f64) -> usize {
    // Guarded: kurbo subdivides without end on huge finite coordinates.
    let len = measured_arclen(&PathSeg::Cubic(*c), 1e-6);
    let by_length = ((len / (tol * 0.5)).ceil() as usize).clamp(4, 256);
    if is_straight(c, tol * SAMPLE_GAP * 0.5) {
        return by_length;
    }
    by_length.max((0.75 * largest_second_difference(c) / (tol * SAMPLE_GAP)).sqrt().ceil() as usize)
}

/// How many evenly spaced straight lines keep `c` within `tol` of them.
fn line_steps(c: &CubicBez, tol: f64) -> usize {
    (0.75 * largest_second_difference(c) / tol).sqrt().ceil() as usize
}

/// Refit consecutive segments with at most `budget` samples. A segment that needs more samples than
/// [`MAX_SEGMENT_SAMPLES`] or than the budget has left, or that comes after [`MAX_RUN_RESULT`] segments
/// of result, stays as it is, and the segments on each side of it are refitted without it. With
/// `straight_lines` such a segment becomes [`line_steps`] lines, or as many as those limits allow when
/// that is fewer, and then it can pass the tolerance. `ends`, when the whole run is refitted as one
/// part, is the direction the refit leaves and arrives along.
#[cfg(test)]
pub(crate) fn simplify_run_within(run: &[Seg], opts: &SimplifyOptions, budget: usize, ends: Option<Vec2>) -> Vec<Seg> {
    simplify_run_with_origin(run, opts, budget, ends, 0.0, false).unwrap_or_default().0
}

/// Returns `None` if positive flow encounters nonfinite samples or grid values anywhere in the run.
fn simplify_run_with_origin(
    run: &[Seg],
    opts: &SimplifyOptions,
    mut budget: usize,
    ends: Option<Vec2>,
    flow: f64,
    track: bool,
) -> Option<(Vec<Seg>, BTreeMap<usize, usize>)> {
    let mut origin = RunOrigins { track, ..Default::default() };
    let tol = opts.tolerance.max(1e-6);
    let mut cuts: Vec<usize> = (1..run.len()).filter(|&i| turn_deg(&run[i - 1], &run[i]) > opts.corner_angle_deg).collect();
    cuts.insert(0, 0);
    cuts.push(run.len());
    let mut result: Vec<Seg> = Vec::new();
    // Whether `part` starts where `run` does and whether it ends where `run` does, for the free ends.
    let free = |part: &[(&Seg, usize, usize)]| {
        let starts = part.first().zip(run.first()).is_some_and(|((s, _, _), r)| std::ptr::eq(*s, r));
        let ends = part.last().zip(run.last()).is_some_and(|((s, _, _), r)| std::ptr::eq(*s, r));
        [opts.free_start && starts, opts.free_end && ends]
    };
    for w in cuts.windows(2) {
        let piece = &run[w[0]..w[1]];
        let mut part: Vec<(&Seg, usize, usize)> = Vec::new();
        let mut part_samples = 0;
        for (offset, s) in piece.iter().enumerate() {
            let source = w[0] + offset;
            let steps = sample_steps(&s.c, tol);
            if steps <= budget.min(MAX_SEGMENT_SAMPLES) && result.len() < MAX_RUN_RESULT {
                if part_samples + steps > MAX_FIT_SAMPLES {
                    refit_part(&part, opts, flow, None, free(&part), &mut result, &mut origin)?;
                    part.clear();
                    part_samples = 0;
                }
                budget -= steps;
                part_samples += steps;
                part.push((s, steps, source));
            } else {
                part_samples = 0;
                refit_part(&part, opts, flow, None, free(&part), &mut result, &mut origin)?;
                part.clear();
                record_origin(&mut origin, source, result.len(), true);
                if opts.straight_lines {
                    let room = MAX_RUN_RESULT.saturating_sub(result.len());
                    let lines = line_steps(&s.c, tol).min(budget.min(MAX_SEGMENT_SAMPLES)).min(room).max(1);
                    budget = budget.saturating_sub(lines);
                    let mut pts = Vec::new();
                    sample(&s.c, lines, &mut pts, true);
                    result.extend(pts.windows(2).map(|p| Seg::line(p[0], p[1])));
                } else {
                    result.push(*s);
                }
                record_origin(&mut origin, source + 1, result.len(), true);
            }
        }
        refit_part(&part, opts, flow, ends.filter(|_| part.len() == run.len()), free(&part), &mut result, &mut origin)?;
    }
    let origin = origin.resolve(run, &result);
    Some((result, origin))
}

/// Adds the refit of `part`, consecutive segments with no corner between them and the steps to
/// sample each one with, to `result`. `ends`, given only when `part` is a whole closed loop, is the
/// direction it leaves and arrives along; when the loop is smoothed, the smoothing runs across its
/// start and the direction comes from the smoothed samples there. `free` says whether the start and
/// the end of `part` are free ends of an open subpath: when it is smoothed, the refit leaves such a
/// start and arrives at such an end along [`free_end_direction`], or along its first or last segment
/// when that gives none or turns from the segment by 90° or more.
fn refit_part(
    part: &[(&Seg, usize, usize)],
    opts: &SimplifyOptions,
    flow: f64,
    mut ends: Option<Vec2>,
    free: [bool; 2],
    result: &mut Vec<Seg>,
    origin: &mut RunOrigins,
) -> Option<()> {
    let (Some((first, _, source_start)), Some((last, _, source_end))) = (part.first(), part.last()) else { return Some(()) };
    let mut pts = Vec::new();
    let mut sources = BTreeMap::new();
    for (k, (s, steps, source)) in part.iter().enumerate() {
        if origin.track {
            sources.insert(pts.len().saturating_sub(usize::from(k > 0)), *source);
        }
        sample(&s.c, *steps, &mut pts, k == 0);
    }
    let from = result.len();
    record_origin(origin, *source_start, from, true);
    let mut tol = opts.tolerance.max(1e-6);
    let (mut t0, mut t1) = (start_tangent(&first.c), end_tangent(&last.c));
    if flow > 0.0 {
        if pts.iter().any(|p| !p.is_finite()) {
            return None;
        }
        if ends.is_some() {
            pts = flow_loop(&pts, flow)?;
            if let (Some(&next), Some(&prev)) = (pts.get(1), pts.len().checked_sub(2).and_then(|i| pts.get(i))) {
                let tangent = next - prev;
                if !tangent.is_finite() {
                    return None;
                }
                ends = unit(tangent).or(ends);
            }
        } else {
            let (smoothed, [d0, d1]) = flow_open(&pts, flow)?;
            if free[0]
                && let Some(d) = d0
            {
                t0 = d;
            }
            if free[1]
                && let Some(d) = d1
            {
                t1 = d;
            }
            pts = smoothed;
        }
    } else if opts.smooth > 0.0 {
        let smoothed = if ends.is_some() { smooth_loop_points(&pts, opts.smooth) } else { smooth_points(&pts, opts.smooth) };
        if ends.is_some()
            && let (Some(&next), Some(&prev)) = (smoothed.get(1), smoothed.len().checked_sub(2).and_then(|i| smoothed.get(i)))
        {
            ends = unit(next - prev).or(ends);
        }
        if ends.is_none() {
            if free[0]
                && let Some(d) = free_end_direction(&smoothed, opts.smooth, false).filter(|d| d.dot(t0) > 0.0)
            {
                t0 = d;
            }
            if free[1]
                && let Some(d) = free_end_direction(&smoothed, opts.smooth, true).filter(|d| d.dot(t1) > 0.0)
            {
                t1 = d;
            }
        }
        if opts.smooth_moved_only {
            tol = tol.min((2.0 * smoothing_moved(&pts, &smoothed)).max(tol * SMOOTH_MOVED_FLOOR));
        }
        pts = smoothed;
    }
    if opts.straight_lines {
        let keep = rdp_indices(&pts, tol * (1.0 - SAMPLE_GAP));
        if origin.track {
            for (new, sample) in keep.iter().enumerate() {
                if let Some(&old) = sources.get(sample) {
                    record_origin(origin, old, result.len() + new, false);
                }
            }
        }
        result.extend(keep.windows(2).filter_map(|w| Some(Seg::line(*pts.get(*w.first()?)?, *pts.get(*w.get(1)?)?))));
        record_origin(origin, source_end + 1, result.len(), true);
        return Some(());
    }
    // The fit may be `tol * 0.98` from the lines between the samples, those lines may be
    // `SAMPLE_GAP` of `tol` from the path, and the curve the test below turns into a line moves by up
    // to 1.5% of `tol`: 3/4 of how far its handles may be from the line. The fitted curves join
    // smoothly, so a curve becomes a line only when the line keeps both of its joins smooth. The last
    // curve of a loop fitted across its start leaves along the loop's first segment.
    let (t0, t1) = ends.map_or((t0, t1), |d| (d, d));
    let mut sample_ends = Vec::new();
    let fitted = fit_cubics_with_origin(&pts, t0, t1, tol * 0.98, origin.track.then_some(&mut sample_ends));
    let mut arrive = t0;
    for (k, &c) in fitted.iter().enumerate() {
        let leave = match fitted.get(k + 1) {
            Some(next) => start_tangent(next),
            None if ends.is_some() => result.get(from).map_or(t1, |s| start_tangent(&s.c)),
            None => t1,
        };
        let line = is_straight(&c, tol * 0.02) && line_keeps_joins(&c, arrive, leave);
        arrive = if line { unit(c.p3 - c.p0).unwrap_or(arrive) } else { end_tangent(&c) };
        result.push(if line { Seg::line(c.p0, c.p3) } else { Seg { c, line } });
        if origin.track
            && let Some(&old) = sample_ends.get(k).and_then(|end| sources.get(end))
        {
            record_origin(origin, old, result.len(), false);
        }
    }
    record_origin(origin, source_end + 1, result.len(), true);
    Some(())
}

/// Most degrees between the line from a refitted curve's start to its end and the directions the
/// path arrives and leaves along, for the curve to become that line: so every join next to such a
/// line turns by at most this much. VectorCraft's own value.
const LINE_JOIN_DEG: f64 = 0.5;

/// Whether the line from `c.p0` to `c.p3` is within [`LINE_JOIN_DEG`] of `arrive`, the direction the
/// path arrives at `c.p0` along, and of `leave`, the direction it leaves `c.p3` along. A curve whose
/// ends are at one point, or a direction of no length, gives `false`.
fn line_keeps_joins(c: &CubicBez, arrive: Vec2, leave: Vec2) -> bool {
    let (Some(dir), Some(arrive), Some(leave)) = (unit(c.p3 - c.p0), unit(arrive), unit(leave)) else { return false };
    let min = LINE_JOIN_DEG.to_radians().cos();
    dir.dot(arrive) >= min && dir.dot(leave) >= min
}

/// `pts` (a run's samples, in order) smoothed along the path: each point becomes the Gaussian-weighted
/// mean of the points around it, `sigma` points of arc length wide, the window narrowing towards the
/// ends so that the first and last points stay where they are. Consecutive samples within
/// 1/[`SMOOTH_GROUP`] of a spread of each other along the path are weighed together, as their count at
/// their mean place, so the work per point is bounded by the groups within three spreads of it however
/// densely the path is sampled.
fn smooth_points(pts: &[Point], sigma: f64) -> Vec<Point> {
    smooth_points_counted(pts, sigma, &mut 0)
}

/// [`smooth_points`] for the samples `pts` of a whole closed loop, whose last sample is its first:
/// the samples at its start are smoothed like the others, and the first and last ones move together.
/// The loop is smoothed twice as an open run of the same samples, once from its start and once from
/// the sample nearest halfway round by length, where [`smooth_points`] keeps each run's ends in place.
/// Each sample takes a blend of the two that runs smoothly round the loop, with weights
/// `(1 ± cos θ) / 2`: `θ` goes from 0 at the start to π at the halfway sample and on to 2π at the end,
/// in proportion to length, so the start takes only the second run and the halfway sample only the
/// first, and no sample takes any of a run's fixed ends.
fn smooth_loop_points(pts: &[Point], sigma: f64) -> Vec<Point> {
    let Some(m) = pts.len().checked_sub(1).filter(|&m| m >= 3) else { return smooth_points(pts, sigma) };
    let mut along = Vec::with_capacity(pts.len());
    let mut total = 0.0;
    for (i, p) in pts.iter().enumerate() {
        if let Some(prev) = i.checked_sub(1).and_then(|j| pts.get(j)) {
            total += prev.distance(*p);
        }
        along.push(total);
    }
    if !(total.is_finite() && total > 0.0) {
        return smooth_points(pts, sigma);
    }
    let half = (1..m).min_by(|&a, &b| (along[a] - total / 2.0).abs().total_cmp(&(along[b] - total / 2.0).abs())).unwrap_or(m / 2);
    let mid = along[half];
    if !(mid > 0.0 && mid < total) {
        return smooth_points(pts, sigma);
    }
    let ring = &pts[..m];
    let turned: Vec<Point> = ring[half..].iter().chain(&ring[..=half]).copied().collect();
    let from_half = smooth_points(&turned, sigma);
    let mut out = smooth_points(pts, sigma);
    for (i, (p, &s)) in out.iter_mut().zip(&along).enumerate() {
        // Sample `i` of the loop is sample `i - half` of `turned`, round the loop.
        let Some(&q) = from_half.get((i + m - half) % m) else { continue };
        let theta = if s <= mid { s / mid } else { 1.0 + (s - mid) / (total - mid) } * std::f64::consts::PI;
        let w = 0.5 * (1.0 + theta.cos());
        *p = p.lerp(q, w);
    }
    if let Some(&start) = out.first()
        && let Some(end) = out.last_mut()
    {
        *end = start;
    }
    out
}

/// Fewest steps of the even grid [`flow_open`] and [`flow_loop`] smooth a run on.
const FLOW_GRID_MIN: usize = 256;

/// Most steps of that grid, which bounds the work of smoothing one run however densely it is
/// sampled.
const FLOW_GRID_MAX: usize = 1 << 16;

/// Grid steps per spread of the smoothing, within [`FLOW_GRID_MIN`] and [`FLOW_GRID_MAX`].
const FLOW_GRID_PER_SPREAD: f64 = 8.0;

/// The arc length of each of `pts` from the first, and the total, when the total is finite.
fn arc_lengths(pts: &[Point]) -> Option<(Vec<f64>, f64)> {
    let mut s = Vec::with_capacity(pts.len());
    let mut total = 0.0;
    for (i, p) in pts.iter().enumerate() {
        if let Some(prev) = i.checked_sub(1).and_then(|j| pts.get(j)) {
            total += prev.distance(*p);
        }
        s.push(total);
    }
    total.is_finite().then_some((s, total))
}

/// The integral along the path of the values `v` (one per sample, at arc lengths `s`, straight
/// between samples) from the start to each sample.
fn running_integral(s: &[f64], v: &[Vec2]) -> Option<Vec<Vec2>> {
    let mut acc = Vec2::ZERO;
    let mut out = Vec::with_capacity(v.len());
    for (i, &vi) in v.iter().enumerate() {
        if let (Some(j), Some(&si)) = (i.checked_sub(1), s.get(i))
            && let (Some(&sj), Some(&vj)) = (s.get(j), v.get(j))
        {
            acc += (vj + vi) * (0.5 * (si - sj));
            if !acc.is_finite() {
                return None;
            }
        }
        out.push(acc);
    }
    Some(out)
}

/// The integral of `v` from the start to arc length `x`, within the run: `integral` is
/// [`running_integral`] of `v`.
fn integral_to(s: &[f64], v: &[Vec2], integral: &[Vec2], x: f64) -> Vec2 {
    let n = s.len().min(v.len()).min(integral.len());
    if n == 0 {
        return Vec2::ZERO;
    }
    let j = s.partition_point(|&t| t <= x).saturating_sub(1).min(n - 1);
    let (Some(&sj), Some(&vj), Some(&ij)) = (s.get(j), v.get(j), integral.get(j)) else { return Vec2::ZERO };
    let dx = x - sj;
    let slope = match (s.get(j + 1), v.get(j + 1)) {
        (Some(&sn), Some(&vn)) if sn > sj && j + 1 < n => (vn - vj) / (sn - sj),
        _ => Vec2::ZERO,
    };
    ij + vj * dx + slope * (0.5 * dx * dx)
}

/// How many grid steps a run is smoothed on for a spread of `flow` of its length.
fn flow_steps(flow: f64) -> usize {
    let m = (FLOW_GRID_PER_SPREAD / flow).ceil();
    if m.is_finite() { (m as usize).clamp(FLOW_GRID_MIN, FLOW_GRID_MAX) } else { FLOW_GRID_MAX }
}

/// The weights of a Gaussian of `spread` grid steps, from step 0 out to four spreads (at least one
/// step), which add up to 1 over both sides.
fn gaussian_taps(spread: f64) -> Vec<f64> {
    let reach = (4.0 * spread).ceil().max(1.0) as usize;
    let mut g: Vec<f64> = (0..=reach)
        .map(|t| {
            let offset = t as f64 / spread;
            (-0.5 * offset * offset).exp()
        })
        .collect();
    let sum: f64 = g.iter().enumerate().map(|(t, w)| if t == 0 { *w } else { 2.0 * w }).sum();
    if sum.is_finite() && sum > 0.0 {
        g.iter_mut().for_each(|w| *w /= sum);
    }
    g
}

/// The samples `pts` of an open run smoothed by a Gaussian of `flow` times the run's length along
/// it, with both ends held. The run's offset from the straight line between its ends is smoothed
/// with that offset mirrored, its sign turned, past each end, so points near an end are smoothed as
/// fully as any other while the ends stay where they are. The `k`-th half-wave of the offset along
/// the run keeps `exp(-(k π flow)² / 2)` of its height: one bend that spans the whole run is `k = 1`.
/// The smoothing runs on an even grid ([`flow_steps`]). Short runs evaluate only the grid cells
/// needed for their samples and end directions. → (the smoothed samples, the directions the smoothed run leaves its first point and
/// arrives at its last point along). Short or zero-length runs come back as they are, with no
/// directions. Nonfinite results give `None`.
fn flow_open(pts: &[Point], flow: f64) -> Option<(Vec<Point>, [Option<Vec2>; 2])> {
    let (Some(&a), Some(&b)) = (pts.first(), pts.last()) else { return Some((Vec::new(), [None, None])) };
    if pts.len() < 3 || !flow.is_finite() || flow <= 0.0 {
        return Some((pts.to_vec(), [None, None]));
    }
    let (s, total) = arc_lengths(pts)?;
    if total == 0.0 {
        return Some((pts.to_vec(), [None, None]));
    }
    let chord = (b - a) / total;
    let offset: Vec<Vec2> = pts.iter().zip(&s).map(|(&p, &si)| p - (a + chord * si)).collect();
    if offset.iter().all(|v| v.hypot() <= 4.0 * f64::EPSILON * total) {
        return Some((pts.to_vec(), [unit(chord); 2]));
    }
    let integral = running_integral(&s, &offset)?;
    let m = flow_steps(flow);
    let h = total / m as f64;
    if h == 0.0 {
        return None;
    }
    // The mean offset over each grid step, 0 at the ends.
    let mean_at = |k: usize| {
        if k == 0 || k == m {
            return Vec2::ZERO;
        }
        let x = k as f64 * h;
        (integral_to(&s, &offset, &integral, x + 0.5 * h) - integral_to(&s, &offset, &integral, x - 0.5 * h)) / h
    };
    // Each sample needs at most two cells and the end directions need at most six.
    let needed = pts.len().saturating_mul(2).saturating_add(6);
    let taps = gaussian_taps(flow * m as f64);
    let means: Vec<Vec2> = if needed.saturating_mul(2 * taps.len()) >= m { (0..=m).map(mean_at).collect() } else { Vec::new() };
    if means.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let mean = |k| means.get(k).copied().unwrap_or_else(|| mean_at(k));
    // The offset mirrored with its sign turned past each end, repeating every two lengths.
    let period = 2 * m as i64;
    let mirrored = |j: i64| -> Vec2 {
        let r = j.rem_euclid(period) as usize;
        if r <= m { mean(r) } else { -mean(2 * m - r) }
    };
    let smooth_at = |k: usize| {
        #[cfg(test)]
        tests::count_flow_cells();
        let k = k as i64;
        let mut acc = mirrored(k) * taps.first().copied().unwrap_or(1.0);
        for (t, &w) in taps.iter().enumerate().skip(1) {
            acc += (mirrored(k - t as i64) + mirrored(k + t as i64)) * w;
        }
        acc
    };
    let smoothed: Vec<Vec2> = if needed >= m { (0..=m).map(smooth_at).collect() } else { Vec::new() };
    if smoothed.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let at = |k| smoothed.get(k).copied().unwrap_or_else(|| smooth_at(k));
    let mut out: Vec<Point> = s
        .iter()
        .map(|&si| {
            let x = si / h;
            let k = (x.floor().max(0.0) as usize).min(m - 1);
            a + chord * si + at(k).lerp(at(k + 1), x - k as f64)
        })
        .collect();
    if out.iter().any(|p| !p.is_finite()) {
        return None;
    }
    if let Some(first) = out.first_mut() {
        *first = a;
    }
    if let Some(last) = out.last_mut() {
        *last = b;
    }
    let leave = chord + (at(1) * 4.0 - at(0) * 3.0 - at(2)) / (2.0 * h);
    let arrive = chord + (at(m) * 3.0 - at(m - 1) * 4.0 + at(m - 2)) / (2.0 * h);
    (leave.is_finite() && arrive.is_finite()).then(|| (out, [unit(leave), unit(arrive)]))
}

/// The samples `pts` of a whole closed loop (its last sample is its first) smoothed by a Gaussian
/// of `flow` times its length all the way round, as [`flow_open`] smooths an open run. The part of
/// the loop that goes once round its middle, the ellipse that fits it best, is kept at its size, so
/// the loop rounds towards that ellipse instead of shrinking towards its middle. A loop of fewer
/// than four samples or of zero length comes back as it is. Loops of few samples evaluate only the
/// grid cells needed for their samples. Nonfinite results give `None`.
fn flow_loop(pts: &[Point], flow: f64) -> Option<Vec<Point>> {
    let Some(&origin) = pts.first() else { return Some(Vec::new()) };
    if pts.len() < 4 || !flow.is_finite() || flow <= 0.0 {
        return Some(pts.to_vec());
    }
    let (s, total) = arc_lengths(pts)?;
    if total == 0.0 {
        return Some(pts.to_vec());
    }
    let v: Vec<Vec2> = pts.iter().map(|&p| p - origin).collect();
    let integral = running_integral(&s, &v)?;
    let whole = integral.last().copied().unwrap_or(Vec2::ZERO);
    // The integral from the start to `x`, any number of times round the loop.
    let round = |x: f64| {
        let turns = (x / total).floor();
        whole * turns + integral_to(&s, &v, &integral, x - turns * total)
    };
    let m = flow_steps(flow);
    let h = total / m as f64;
    if h == 0.0 {
        return None;
    }
    let mean_at = |k: usize| {
        #[cfg(test)]
        tests::count_flow_means();
        (round((k as f64 + 0.5) * h) - round((k as f64 - 0.5) * h)) / h
    };
    // Each sample needs at most two cells.
    let needed = pts.len().saturating_mul(2);
    let taps = gaussian_taps(flow * m as f64);
    let means: Vec<Vec2> = if needed.saturating_mul(2 * taps.len()) >= m { (0..m).map(mean_at).collect() } else { Vec::new() };
    if means.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let mean = |j: i64| {
        let k = j.rem_euclid(m as i64) as usize;
        means.get(k).copied().unwrap_or_else(|| mean_at(k))
    };
    // The smoothing scales the once-round part by `kept`; put back the rest of it.
    let angle = |k: usize| std::f64::consts::TAU * k as f64 / m as f64;
    let kept = taps.iter().enumerate().map(|(t, &w)| if t == 0 { w } else { 2.0 * w * angle(t).cos() }).sum::<f64>();
    let (cos, sin) = if means.is_empty() {
        once_round(&s, &v, h, m, mean_at)
    } else {
        means.iter().enumerate().fold((Vec2::ZERO, Vec2::ZERO), |(cos, sin), (k, &p)| (cos + p * angle(k).cos(), sin + p * angle(k).sin()))
    };
    let scale = 2.0 / m as f64 * (1.0 - kept);
    let smooth_at = |k: usize| {
        #[cfg(test)]
        tests::count_flow_cells();
        let j = k as i64;
        let mut acc = mean(j) * taps.first().copied().unwrap_or(1.0);
        for (t, &w) in taps.iter().enumerate().skip(1) {
            acc += (mean(j - t as i64) + mean(j + t as i64)) * w;
        }
        acc + (cos * angle(k).cos() + sin * angle(k).sin()) * scale
    };
    let smoothed: Vec<Vec2> = if needed >= m { (0..m).map(smooth_at).collect() } else { Vec::new() };
    if smoothed.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let at = |k: usize| smoothed.get(k % m).copied().unwrap_or_else(|| smooth_at(k % m));
    let mut out: Vec<Point> = s
        .iter()
        .map(|&si| {
            let x = si / h;
            let k = (x.floor().max(0.0) as usize).min(m - 1);
            origin + at(k).lerp(at(k + 1), x - k as f64)
        })
        .collect();
    if out.iter().any(|p| !p.is_finite()) {
        return None;
    }
    if let Some(&start) = out.first()
        && let Some(end) = out.last_mut()
    {
        *end = start;
    }
    Some(out)
}

/// The sums, over the `m` grid cells of a loop, of the mean of `v` in each cell (`mean_at`) times the
/// cosine and times the sine of the cell's angle round the loop. `v` has a value per sample, at arc
/// lengths `s`, straight between samples, and cell `k` is `h` long with its middle at `k * h`. Only
/// the cells with a sample in them are added one by one. A run of cells between two samples is added
/// at once: the mean in each is the value at its middle, `a + b * j` for the `j`-th cell from the
/// middle of the run.
fn once_round(s: &[f64], v: &[Vec2], h: f64, m: usize, mean_at: impl Fn(usize) -> Vec2) -> (Vec2, Vec2) {
    let step = std::f64::consts::TAU / m as f64;
    let (sin_half, cos_half) = (0.5 * step).sin_cos();
    let (mut cos, mut sin) = (Vec2::ZERO, Vec2::ZERO);
    let mut next = 0;
    for (ends, values) in s.windows(2).zip(v.windows(2)) {
        let (&[s0, s1], &[v0, v1]) = (ends, values) else { continue };
        // The cells wholly between the two samples, from `from` up to `to`.
        let from = ((s0 / h + 0.5).ceil() as usize).max(next);
        let to = ((s1 / h + 0.5).floor() as usize).min(m);
        if from >= to {
            continue;
        }
        for k in next..from {
            let (p, (sk, ck)) = (mean_at(k), (step * k as f64).sin_cos());
            cos += p * ck;
            sin += p * sk;
        }
        next = to;
        let n = (to - from) as f64;
        let middle = 0.5 * (from + to - 1) as f64;
        let slope = (v1 - v0) / (s1 - s0);
        let (a, b) = (v0 + slope * (middle * h - s0), slope * h);
        // Over the run, the sum of `cos(j * step)`, and of `-j * sin(j * step)`, its derivative by `step`.
        let (sin_run, cos_run) = (0.5 * step * n).sin_cos();
        let even = sin_run / sin_half;
        let odd = (n * cos_run * sin_half - sin_run * cos_half) / (2.0 * sin_half * sin_half);
        let (sm, cm) = (step * middle).sin_cos();
        cos += a * (even * cm) + b * (odd * sm);
        sin += a * (even * sm) - b * (odd * cm);
    }
    for k in next..m {
        let (p, (sk, ck)) = (mean_at(k), (step * k as f64).sin_cos());
        cos += p * ck;
        sin += p * sk;
    }
    (cos, sin)
}

/// How far [`smooth_points`] moved the samples `pts` to `smoothed` (the same number of points, in
/// order) across the path: the largest distance from a smoothed point to the lines between the
/// samples up to two on either side of the one it came from.
fn smoothing_moved(pts: &[Point], smoothed: &[Point]) -> f64 {
    smoothed
        .iter()
        .enumerate()
        .map(|(i, &q)| {
            let own = pts.get(i).map_or(f64::INFINITY, |p| p.distance(q));
            let (lo, hi) = (i.saturating_sub(2), (i + 2).min(pts.len().saturating_sub(1)));
            (lo..hi).filter_map(|j| Some(Line::new(*pts.get(j)?, *pts.get(j + 1)?).nearest(q, 1e-9).distance_sq.sqrt())).fold(own, f64::min)
        })
        .fold(0.0, f64::max)
}

/// How far along the path, in spreads of the smoothing, [`free_end_direction`] looks from the end:
/// as far as the Gaussian reaches. VectorCraft's own value.
const FREE_END_SPREADS: f64 = 3.0;

/// [`free_end_direction`] gives no direction when the path near the end spreads out from it more
/// evenly than this: the ratio of the least to the most squared distance from a line through the end,
/// over all such lines. VectorCraft's own value.
const FREE_END_MAX_SPREAD: f64 = 1.0 / 3.0;

/// The direction the samples `pts` of an open run leave their first point along, or with `at_end`
/// arrive at their last point along: the direction of the line through that point that the path
/// within [`FREE_END_SPREADS`] spreads `sigma` of it along its length, and at most half its length,
/// lies closest to by the least sum of squared distances, pointing along the path. `None` when the
/// path there has no length or is not finite, when its mean point is within a tenth of its length
/// there of that point (it doubles back), or when it spreads from that point more evenly than
/// [`FREE_END_MAX_SPREAD`].
fn free_end_direction(pts: &[Point], sigma: f64, at_end: bool) -> Option<Vec2> {
    let n = pts.len();
    let total: f64 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    let reach = (FREE_END_SPREADS * sigma).min(total / 2.0);
    if !(reach.is_finite() && reach > 0.0) {
        return None;
    }
    let at = |i: usize| pts.get(if at_end { n - 1 - i } else { i }).copied();
    let origin = at(0)?;
    // The integrals along the path of v vᵀ and of v, for v from the end to each point.
    let (mut sxx, mut sxy, mut syy, mut sum, mut along) = (0.0, 0.0, 0.0, Vec2::ZERO, 0.0);
    let mut a = Vec2::ZERO;
    for i in 1..n {
        let Some(p) = at(i) else { break };
        let mut b = p - origin;
        let mut len = (b - a).hypot();
        if along + len > reach {
            b = a.lerp(b, (reach - along) / len);
            len = reach - along;
        }
        sxx += len * (a.x * a.x + a.x * b.x + b.x * b.x) / 3.0;
        syy += len * (a.y * a.y + a.y * b.y + b.y * b.y) / 3.0;
        sxy += len * (2.0 * a.x * a.y + a.x * b.y + b.x * a.y + 2.0 * b.x * b.y) / 6.0;
        sum += (a + b) * (len / 2.0);
        along += len;
        a = b;
        if along >= reach {
            break;
        }
    }
    let (trace, apart) = (sxx + syy, (sxx - syy).hypot(2.0 * sxy));
    // The two principal values are (trace ± apart) / 2.
    if !(trace.is_finite() && apart.is_finite() && trace > 0.0) || trace - apart > FREE_END_MAX_SPREAD * (trace + apart) {
        return None;
    }
    let mean = sum / along;
    if !mean.hypot().is_finite() || mean.hypot() < 0.1 * along {
        return None;
    }
    let d = Vec2::from_angle(0.5 * (2.0 * sxy).atan2(sxx - syy));
    let d = if d.dot(mean) >= 0.0 { d } else { -d };
    unit(if at_end { -d } else { d })
}

/// How many groups of samples a spread holds at most in [`smooth_points`]. Weighing them in groups
/// leaves each smoothed point within a thousandth of a spread of the mean of its samples weighed one
/// by one.
const SMOOTH_GROUP: f64 = 16.0;

/// [`smooth_points`], adding the number of sample groups it looks at to `work`.
fn smooth_points_counted(pts: &[Point], sigma: f64, work: &mut usize) -> Vec<Point> {
    let Some(&origin) = pts.first() else { return Vec::new() };
    if pts.len() < 3 || !(sigma.is_finite() && sigma > 0.0) {
        return pts.to_vec();
    }
    let mut s = Vec::with_capacity(pts.len());
    let mut total = 0.0;
    for (i, p) in pts.iter().enumerate() {
        if let Some(prev) = i.checked_sub(1).and_then(|j| pts.get(j)) {
            total += prev.distance(*p);
        }
        s.push(total);
    }
    let groups = SampleGroups::new(pts, &s, origin);
    let (mut lo, mut hi) = (0usize, 0usize);
    pts.iter()
        .zip(&s)
        .map(|(&p, &si)| {
            let reach = (3.0 * sigma).min(si).min(total - si);
            if reach <= 1e-9 {
                return p;
            }
            let spread = reach / 3.0;
            while s.get(lo).is_some_and(|&v| v < si - reach) {
                lo += 1;
            }
            while s.get(hi + 1).is_some_and(|&v| v <= si + reach) {
                hi += 1;
            }
            let window = Window { lo, end: hi + 1, at: si, spread, group: spread / SMOOTH_GROUP };
            let mut acc = Weighed::default();
            groups.weigh(0, (0, pts.len()), &window, &mut acc);
            *work += acc.work;
            if acc.weight > 0.0 { origin + acc.sum / acc.weight } else { p }
        })
        .collect()
}

/// The samples [`smooth_points`] weighs for one point: indices `lo..end`, weighed by a Gaussian of
/// `spread` around arc length `at`, in groups at most `group` long along the path.
struct Window {
    lo: usize,
    end: usize,
    at: f64,
    spread: f64,
    group: f64,
}

/// The sums of halves, quarters and so on of a run's samples, by index: node 0 holds all of them and
/// node `k`'s halves are nodes `2k + 1` and `2k + 2`.
struct SampleGroups<'a> {
    /// Arc length of each sample.
    s: &'a [f64],
    /// Sum of the arc lengths of each node's samples.
    sum_s: Vec<f64>,
    /// Sum of each node's samples, measured from the first sample.
    sum_q: Vec<Vec2>,
}

impl<'a> SampleGroups<'a> {
    fn new(pts: &[Point], s: &'a [f64], origin: Point) -> Self {
        let size = 4 * pts.len();
        let mut groups = Self { s, sum_s: vec![0.0; size], sum_q: vec![Vec2::ZERO; size] };
        groups.build(0, 0, pts.len(), pts, origin);
        groups
    }

    fn build(&mut self, node: usize, l: usize, r: usize, pts: &[Point], origin: Point) {
        if r <= l {
            return;
        }
        let (sum_s, sum_q) = if r - l == 1 {
            (self.s.get(l).copied().unwrap_or(0.0), pts.get(l).map_or(Vec2::ZERO, |&p| p - origin))
        } else {
            let m = l + (r - l) / 2;
            self.build(2 * node + 1, l, m, pts, origin);
            self.build(2 * node + 2, m, r, pts, origin);
            let at = |v: &Vec<f64>, k: usize| v.get(k).copied().unwrap_or(0.0);
            let q = |k: usize| self.sum_q.get(k).copied().unwrap_or(Vec2::ZERO);
            (at(&self.sum_s, 2 * node + 1) + at(&self.sum_s, 2 * node + 2), q(2 * node + 1) + q(2 * node + 2))
        };
        if let Some(a) = self.sum_s.get_mut(node) {
            *a = sum_s;
        }
        if let Some(a) = self.sum_q.get_mut(node) {
            *a = sum_q;
        }
    }

    /// Adds the weighted samples of node `node` (indices `l..r`) that are inside `w` to `acc`: a node
    /// inside `w` no longer than its groups as its count at its mean arc length, any other node by
    /// its halves.
    fn weigh(&self, node: usize, (l, r): (usize, usize), w: &Window, acc: &mut Weighed) {
        if r <= w.lo || l >= w.end || r <= l {
            return;
        }
        acc.work += 1;
        let length = self.s.get(r - 1).copied().unwrap_or(0.0) - self.s.get(l).copied().unwrap_or(0.0);
        // One sample is always a group, even where arc lengths that overflowed leave `length` NaN.
        if r - l == 1 || (w.lo <= l && r <= w.end && length <= w.group) {
            let count = (r - l) as f64;
            let t = self.sum_s.get(node).copied().unwrap_or(0.0) / count - w.at;
            let g = (-t * t / (2.0 * w.spread * w.spread)).exp();
            acc.sum += self.sum_q.get(node).copied().unwrap_or(Vec2::ZERO) * g;
            acc.weight += count * g;
            return;
        }
        let m = l + (r - l) / 2;
        self.weigh(2 * node + 1, (l, m), w, acc);
        self.weigh(2 * node + 2, (m, r), w, acc);
    }
}

/// What [`SampleGroups::weigh`] has added up: the weighted sum of the samples (from the first
/// sample), the sum of the weights, and the number of nodes looked at.
#[derive(Default)]
struct Weighed {
    sum: Vec2,
    weight: f64,
    work: usize,
}

/// What [`simplify_part`] made of a path.
#[derive(Clone, Debug, PartialEq)]
pub struct SimplifiedPart {
    pub path: PathData,
    /// The segments of the simplified runs, as (subpath, segment) in `path`.
    pub segments: BTreeSet<(usize, usize)>,
    /// Each surviving original anchor's index in `path`, including corners inside refitted runs.
    pub anchors: BTreeMap<(usize, usize), (usize, usize)>,
}

/// Map a key through a refit, using a surviving coincident source in the same subpath when its own mapping is absent.
pub fn refitted_key_anchor(original: &PathData, fitted: &SimplifiedPart, key: (usize, usize)) -> Option<(usize, usize)> {
    refitted_key_anchor_where(original, fitted, key, |_| true)
}

/// Map a key through a refit, restricting coincident fallback outputs to those accepted by `accept`.
pub fn refitted_key_anchor_where(
    original: &PathData,
    fitted: &SimplifiedPart,
    key: (usize, usize),
    accept: impl Fn((usize, usize)) -> bool,
) -> Option<(usize, usize)> {
    if let Some(&mapped) = fitted.anchors.get(&key) {
        return Some(mapped);
    }
    let source = original.subpaths.get(key.0)?;
    let point = source.anchors.get(key.1)?.p;
    fitted.anchors.range((key.0, 0)..=(key.0, usize::MAX)).find_map(|(&(_, i), &mapped)| {
        if !accept(mapped) || source.anchors.get(i)?.p != point {
            return None;
        }
        let output = fitted.path.subpaths.get(mapped.0)?.anchors.get(mapped.1)?;
        (output.p == point).then_some(mapped)
    })
}

/// Simplify only the `segments` (subpath, segment) of `path`: each run of consecutive segments
/// among them (a closed subpath's run may cross its start point) is refitted on its own between its
/// two end anchors, which stay where they are with their handles on the side away from the run.
/// The other segments and anchors stay exactly as they are. A subpath whose every segment is in
/// `segments` is simplified whole, as [`simplify_with`] does. A run whose refit would have more
/// segments than it had is left as it is (except with Convert to Straight Lines). A closed subpath
/// starts where it did, as [`simplify_with`] starts one (`keep_start`), on the run that held its
/// first anchor when that anchor goes.
pub fn simplify_part(path: &PathData, segments: &BTreeSet<(usize, usize)>, opts: &SimplifyOptions) -> SimplifiedPart {
    refit_picked(path, segments, &SimplifyOptions { free_start: false, free_end: false, ..*opts }, None)
}

/// Object › Path › Smooth at slider level `level` ([`smooth_level`]) on only the `segments`
/// (subpath, segment) of `path`, as [`simplify_part`] refits them: each run of consecutive segments
/// among them is smoothed on its own with its two end anchors held. The refit retains the selected
/// run's endpoint tangent constraints, so an existing smooth join can stay smooth and an existing
/// corner can stay a corner. A subpath whose every segment is in `segments` is smoothed whole.
/// Above level 0 a run's refit can have more segments than the run had, as in [`smooth_level`].
/// If the tolerance is zero, the path and its valid selected segments are returned unchanged.
pub fn smooth_part(path: &PathData, segments: &BTreeSet<(usize, usize)>, level: f64) -> SimplifiedPart {
    let opts = smooth_slider_options(path, level);
    if opts.tolerance <= 0.0 {
        return SimplifiedPart {
            path: path.clone(),
            segments: segments.iter().copied().filter(|&(si, i)| path.subpaths.get(si).is_some_and(|sp| i < sp.segment_count())).collect(),
            anchors: path.anchors().map(|(si, ai, _)| ((si, ai), (si, ai))).collect(),
        };
    }
    refit_picked(path, segments, &opts, Some(smooth_flow(level)))
}

/// Refit selected runs with `opts` given for a whole subpath. The Smooth slider supplies its flow
/// and keeps a fully selected subpath whose refit is empty. A partial run has no free end.
fn refit_picked(path: &PathData, segments: &BTreeSet<(usize, usize)>, opts: &SimplifyOptions, smoothing: Option<f64>) -> SimplifiedPart {
    let flow = smoothing.unwrap_or(0.0);
    let (mut runs, mut anchors) = (BTreeSet::new(), BTreeMap::new());
    let mut subpaths = Vec::with_capacity(path.subpaths.len());
    for (si, sp) in path.subpaths.iter().enumerate() {
        let n = sp.segment_count();
        let picked: Vec<bool> = (0..n).map(|i| segments.contains(&(si, i))).collect();
        let ni = subpaths.len();
        if !picked.contains(&true) {
            anchors.extend((0..sp.anchors.len()).map(|ai| ((si, ai), (ni, ai))));
            subpaths.push(sp.clone());
        } else if !picked.contains(&false) {
            let fitted = simplify_subpath_with_origin(sp, opts, flow)
                .or_else(|| smoothing.map(|_| (sp.clone(), (0..sp.anchors.len()).map(|i| (i, i)).collect())));
            if let Some((mut s, kept)) = fitted {
                if smoothing.is_some() && s != *sp {
                    smooth_seam(&mut s, sp, opts.tolerance);
                }
                anchors.extend(kept.into_iter().map(|(ai, i)| ((si, ai), (ni, i))));
                runs.extend((0..s.segment_count()).map(|i| (ni, i)));
                subpaths.push(s);
            }
        } else {
            let (s, segs, kept) = simplify_runs(sp, &picked, &SimplifyOptions { free_start: false, free_end: false, ..*opts }, flow);
            runs.extend(segs.into_iter().map(|i| (ni, i)));
            anchors.extend(kept.into_iter().map(|(old, new)| ((si, old), (ni, new))));
            subpaths.push(s);
        }
    }
    SimplifiedPart { path: PathData::new(subpaths), segments: runs, anchors }
}

/// [`simplify_part`] for a subpath with some but not all segments `picked`: → (the subpath, the
/// segments of its refitted runs, old → new index of each anchor kept).
fn simplify_runs(sp: &SubPath, picked: &[bool], opts: &SimplifyOptions, flow: f64) -> (SubPath, Vec<usize>, Vec<(usize, usize)>) {
    let m = sp.anchors.len();
    let n = picked.len();
    // An anchor inside a run (both its segments picked) goes; a closed subpath's walk starts at the
    // first anchor that stays, so that no run crosses the start of the walk.
    let inside = |a: usize| (sp.closed && a == 0 && picked[n - 1] && picked[0]) || (a > 0 && a < n && picked[a - 1] && picked[a]);
    let start = (0..m).find(|&a| !inside(a)).unwrap_or(0);
    let mut anchors = vec![sp.anchors[start]];
    let mut kept = vec![(start, 0)];
    let mut runs = vec![];
    let mut start_run = None;
    let mut k = 0;
    while k < n {
        let j = (start + k) % n;
        if !picked[j] {
            let next = (j + 1) % m;
            if k + 1 < n || !sp.closed {
                kept.push((next, anchors.len()));
                anchors.push(sp.anchors[next]);
            }
            k += 1;
            continue;
        }
        let len = (k..n).take_while(|&i| picked[(start + i) % n]).count();
        let run: Vec<Seg> = (k..k + len).map(|i| (start + i) % n).map(|i| Seg { c: sp.segment(i), line: sp.segment_is_line(i) }).collect();
        let end = (start + k + len) % m;
        let fitted = simplify_run_with_origin(&run, opts, MAX_RUN_SAMPLES, None, flow, true);
        let (fitted, origin) = fitted.unwrap_or_default();
        let keep_original = fitted.is_empty() || flow == 0.0 && !opts.straight_lines && fitted.len() > run.len();
        let first = anchors.len() - 1;
        if keep_original {
            kept.extend((1..len).map(|i| (((start + k + i) % m), first + i)));
            anchors.extend((k + 1..k + len).map(|i| sp.anchors[(start + i) % m]));
        } else {
            kept.extend(
                origin
                    .into_iter()
                    .filter(|&(old, new)| old > 0 && old < len && new > 0 && new < fitted.len())
                    .filter(|&(old, new)| run.get(old).zip(fitted.get(new)).is_some_and(|(source, output)| source.c.p0 == output.c.p0))
                    .map(|(old, new)| ((start + k + old) % m, first + new)),
            );
            let a = anchors[first];
            anchors[first] = with_handle(a, true, if fitted[0].line { a.p } else { fitted[0].c.p1 });
            for w in fitted.windows(2) {
                let p = w[1].c.p0;
                let h_in = if w[0].line { p } else { w[0].c.p2 };
                let h_out = if w[1].line { p } else { w[1].c.p1 };
                anchors.push(Anchor::with_handles(p, h_in, h_out));
            }
        }
        // The run's segments, from its first anchor on: a run back to the walk's start ends with
        // the closing segment, the last index.
        let segs = first..first + if keep_original { run.len() } else { fitted.len() };
        if sp.closed
            && let Some(i) = (k + 1..k + len).find(|&i| (start + i) % m == 0)
        {
            // The run that held the old first anchor.
            start_run = Some((segs.clone(), keep_original.then_some(first + (i - k))));
        }
        runs.extend(segs);
        let end_seg = fitted.last().filter(|_| !keep_original);
        if sp.closed && k + len == n {
            // The run ends where the walk started.
            if let Some(s) = end_seg {
                anchors[0] = with_handle(anchors[0], false, if s.line { anchors[0].p } else { s.c.p2 });
            }
        } else {
            let a = sp.anchors[end];
            kept.push((end, anchors.len()));
            anchors.push(match end_seg {
                Some(s) => with_handle(a, false, if s.line { a.p } else { s.c.p2 }),
                None => a,
            });
        }
        k += len;
    }
    // Reserve an open subpath's endpoints for its original first and last anchors.
    if !sp.closed
        && let Some((old_last, new_last)) = m.checked_sub(1).zip(anchors.len().checked_sub(1))
    {
        kept.retain(|&(old, new)| old != 0 && old != old_last && new != 0 && new != new_last);
        kept.extend([(0, 0), (old_last, new_last)]);
    }
    // A closed subpath starts where it did: the walk already starts at its first anchor when that
    // stays, and otherwise the run that held it starts the path ([`keep_start`] on that run's
    // segments alone, so no other segment changes), with the runs and anchors kept renumbered.
    let Some((within, original_start)) = start_run else { return (SubPath::new(anchors, sp.closed), runs, kept) };
    let (out, cut, first) = if let Some(first) = original_start {
        // The fallback copied the old start, so its index is known even for coincident or nonfinite points.
        anchors.rotate_left(first);
        (SubPath::new(anchors, sp.closed), None, first)
    } else {
        keep_start(SubPath::new(anchors, sp.closed), sp, within)
    };
    let len = out.anchors.len();
    if len == 0 {
        return (out, runs, kept);
    }
    let turned = |i: usize| (i + len - first) % len;
    let after_cut = |i: usize| i + usize::from(cut.is_some_and(|c| i > c));
    let runs = runs.into_iter().flat_map(|s| [Some(after_cut(s)), (cut == Some(s)).then(|| s + 1)].into_iter().flatten()).map(turned).collect();
    let mut kept: Vec<_> = kept.into_iter().map(|(old, new)| (old, turned(after_cut(new)))).collect();
    // Map the original start to the restored start when no surviving anchor owns it.
    if sp.closed
        && !kept.iter().any(|&(old, new)| old == 0 || new == 0)
        && sp.anchors.first().zip(out.anchors.first()).is_some_and(|(old, new)| old.p.distance(new.p) <= 1e-9)
    {
        kept.push((0, 0));
    }
    (out, runs, kept)
}

/// `a` with its out (`out`) or in handle at `h` and the other as it is: still smooth when it was
/// and its handles still line up, a corner otherwise.
fn with_handle(a: Anchor, out: bool, h: Point) -> Anchor {
    let (h_in, h_out) = if out { (a.h_in, h) } else { (h, a.h_out) };
    let kind = if a.kind == AnchorKind::Smooth { Anchor::with_handles(a.p, h_in, h_out).kind } else { AnchorKind::Corner };
    Anchor { p: a.p, h_in, h_out, kind }
}

/// Ramer–Douglas–Peucker polyline reduction. Each point dropped is within `tol` of the line segment
/// that replaces it: a point beyond either end of the segment is measured to that end.
fn rdp_indices(pts: &[Point], tol: f64) -> Vec<usize> {
    if pts.len() < 3 {
        return (0..pts.len()).collect();
    }
    let mut keep = vec![false; pts.len()];
    keep[0] = true;
    keep[pts.len() - 1] = true;
    let mut stack = vec![(0, pts.len() - 1)];
    // Distances measured at most: lopsided splits (a shallow zigzag) make it quadratic. Past it,
    // the points of the parts left are kept as they are.
    let mut budget = pts.len().saturating_mul(64).saturating_add(1 << 20);
    while let Some((a, b)) = stack.pop() {
        budget = match budget.checked_sub(b - a) {
            Some(left) => left,
            None => {
                keep[a..=b].fill(true);
                continue;
            }
        };
        let (pa, pb) = (pts[a], pts[b]);
        let chord = pb - pa;
        let len2 = chord.hypot2();
        let mut best = (0.0, a);
        for (i, &p) in pts.iter().enumerate().take(b).skip(a + 1) {
            let d = if len2 < 1e-24 { p.distance(pa) } else { p.distance(pa + chord * ((p - pa).dot(chord) / len2).clamp(0.0, 1.0)) };
            if d > best.0 {
                best = (d, i);
            }
        }
        if best.0 > tol {
            keep[best.1] = true;
            stack.push((a, best.1));
            stack.push((best.1, b));
        }
    }
    keep.into_iter().enumerate().filter_map(|(i, kept)| kept.then_some(i)).collect()
}

/// Object → Path → Smooth: pull handles towards Catmull-Rom-like tangents. `amount` ∈ [0, 1]
/// (0 = unchanged, 1 = fully smooth). Endpoints of open paths keep their handles.
pub fn smooth(path: &PathData, amount: f64) -> PathData {
    let t = amount.clamp(0.0, 1.0);
    let mut out = path.clone();
    for sp in &mut out.subpaths {
        let n = sp.anchors.len();
        if n < 3 {
            continue;
        }
        let orig = sp.anchors.clone();
        for i in 0..n {
            if !sp.closed && (i == 0 || i == n - 1) {
                continue;
            }
            let prev = orig[(i + n - 1) % n].p;
            let next = orig[(i + 1) % n].p;
            let p = orig[i].p;
            let Some(dir) = crate::fit::unit(next - prev) else { continue };
            let tin = p - dir * (p.distance(prev) / 3.0);
            let tout = p + dir * (p.distance(next) / 3.0);
            let a = &orig[i];
            let h_in = a.h_in.lerp(tin, t);
            let h_out = a.h_out.lerp(tout, t);
            sp.anchors[i] = Anchor::with_handles(p, h_in, h_out);
        }
    }
    out
}

/// The Smooth slider's level Auto-Smooth picks, halfway between minimum and maximum smoothing.
/// VectorCraft's own rule: the help page says only that Auto-Smooth smooths the path automatically
/// (<https://helpx.adobe.com/illustrator/desktop/draw-shapes-and-paths/modify-paths/refine-path-segments-with-the-smooth-slider.html>).
/// [`smooth_level`] already scales with each path's size, so one level suits every path.
pub const SMOOTH_AUTO_LEVEL: f64 = 50.0;

/// A Smooth slider level as given: one outside 0..=100 counts as the nearer end, and one that is not
/// a number as [`SMOOTH_AUTO_LEVEL`].
fn smooth_slider_level(level: f64) -> f64 {
    if level.is_finite() { level.clamp(0.0, 100.0) } else { SMOOTH_AUTO_LEVEL }
}

/// How the share of each run's length that Object › Path › Smooth smooths it by ([`smooth_flow`])
/// rises steadily with the slider level: `FLOW_RISE * (exp(FLOW_RATE * level) - 1)`.
/// VectorCraft's own values.
const FLOW_RISE: f64 = 0.004;

/// See [`FLOW_RISE`].
const FLOW_RATE: f64 = 0.025;

/// How much more the share rises over the last levels: `FLOW_TOP * (level / 100)^FLOW_TOP_POWER`. At
/// level 100 the share is 0.18 in all: a bend that spans the whole run keeps 85 % of its height and
/// one a quarter as long 8 %, so waves along a path give way to one arc. VectorCraft's own values.
const FLOW_TOP: f64 = 0.135;

/// See [`FLOW_TOP`].
const FLOW_TOP_POWER: i32 = 16;

/// The share of each run's length (the spread of the Gaussian, [`flow_open`]) Object › Path › Smooth
/// smooths it by at slider level `level`: 0 at level 0, about 0.01 at level 50, 0.06 at level 90 and
/// 0.18 at level 100 ([`FLOW_RISE`], [`FLOW_TOP`]), so jags go first and the shape of the whole path
/// only at the top of the slider. Spreads below one cell of the finest grid count as zero.
fn smooth_flow(level: f64) -> f64 {
    let level = smooth_slider_level(level);
    let flow = FLOW_RISE * (FLOW_RATE * level).exp_m1() + FLOW_TOP * (level / 100.0).powi(FLOW_TOP_POWER);
    // Cell averaging alone can move samples when the grid cannot resolve the Gaussian.
    if flow < 1.0 / FLOW_GRID_MAX as f64 { 0.0 } else { flow }
}

fn smooth_path_size(path: &PathData) -> f64 {
    let size = path.bounds().map_or(0.0, |bounds| bounds.width().max(bounds.height()));
    if size.is_finite() { size } else { 0.0 }
}

/// The point-based refit options for smoothing via [`simplify_with`] or [`simplify_part`].
/// The tolerance ranges from 0.1 % to 2.5 % of the path's longer side and the smoothing
/// spread ranges from 0 to 5 % of that side.
pub fn smooth_options(path: &PathData, level: f64) -> SimplifyOptions {
    let level = smooth_slider_level(level);
    let size = smooth_path_size(path);
    SimplifyOptions {
        tolerance: size * (0.001 + 0.024 * level / 100.0),
        corner_angle_deg: SMOOTH_CORNER_DEG,
        straight_lines: false,
        smooth: size * 0.05 * level / 100.0,
        smooth_moved_only: false,
        free_start: false,
        free_end: false,
    }
}

/// The refit Object › Path › Smooth makes of `path` at slider level `level` ([`smooth_level`]): a
/// corner only where the path turns back on itself, open ends that leave along the smoothed path,
/// and a refit within 0.1 % (level 0) to 0.5 % (level 100) of the path's longer side of the
/// smoothed path. A path of no finite size gets no refit.
fn smooth_slider_options(path: &PathData, level: f64) -> SimplifyOptions {
    let level = smooth_slider_level(level);
    let size = smooth_path_size(path);
    SimplifyOptions {
        tolerance: size * (0.001 + 0.004 * level / 100.0),
        corner_angle_deg: SMOOTH_CORNER_DEG,
        straight_lines: false,
        smooth: 0.0,
        smooth_moved_only: false,
        free_start: true,
        free_end: true,
    }
}

/// Object › Path › Smooth at slider level `level`, from 0 (minimum smoothing: the path stays within
/// 0.1 % of its longer side of where it was) to 100 (maximum smoothing). The help page names only the
/// two ends; the rest is VectorCraft's own rule (`smooth_flow`, `smooth_slider_options`). Each subpath
/// is smoothed along its length, more the higher the level, so that jags go first, then bumps and
/// waves. It is then refitted with curves as Simplify does, keeping a corner only where the path
/// turns back on itself. A refit with smoothing can use more anchor points than the subpath had,
/// so a rectangle's corners can round even at low levels. At level 0 the refit never increases
/// the anchor count. Closed subpaths stay closed, with no kink left where they start unless
/// rounding it would move the path more than the refit does, and open ones keep their end points.
pub fn smooth_level(path: &PathData, level: f64) -> PathData {
    smooth_level_impl(path, level, None)
}

/// Smooth whole subpaths with the surviving anchors' original indices.
pub fn smooth_level_with_origin(path: &PathData, level: f64) -> SimplifiedPart {
    let mut out = SimplifiedPart { path: PathData::default(), segments: BTreeSet::new(), anchors: BTreeMap::new() };
    out.path = smooth_level_impl(path, level, Some(&mut out.anchors));
    out.segments = out.path.subpaths.iter().enumerate().flat_map(|(si, sp)| (0..sp.segment_count()).map(move |seg| (si, seg))).collect();
    out
}

/// Each surviving original anchor `(subpath, anchor)` with its index in the refitted path.
type AnchorOrigins = BTreeMap<(usize, usize), (usize, usize)>;

fn smooth_level_impl(path: &PathData, level: f64, mut anchors: Option<&mut AnchorOrigins>) -> PathData {
    let opts = smooth_slider_options(path, level);
    let flow = smooth_flow(level);
    let mut subpaths = Vec::new();
    for (si, sp) in path.subpaths.iter().enumerate() {
        let mut kept = BTreeMap::new();
        let fit = if opts.tolerance > 0.0 { simplify_subpath(sp, &opts, flow, anchors.as_ref().map(|_| &mut kept)) } else { None };
        let finish_seam = fit.is_some() || flow == 0.0;
        let mut fit = fit.unwrap_or_else(|| {
            if anchors.is_some() {
                kept = (0..sp.anchors.len()).map(|i| (i, i)).collect();
            }
            sp.clone()
        });
        if finish_seam && fit != *sp {
            smooth_seam(&mut fit, sp, opts.tolerance);
        }
        if let Some(anchors) = anchors.as_deref_mut() {
            anchors.extend(kept.into_iter().map(|(old, new)| ((si, old), (si, new))));
        }
        subpaths.push(fit);
    }
    PathData::new(subpaths)
}

/// [`smooth_level`] keeps a corner only where the path turns by more than this (turns back).
const SMOOTH_CORNER_DEG: f64 = 179.0;

/// A closed subpath's refit leaves its start anchor with the tangents of the original segments on
/// either side of it, a kink when the path had one there: turn it into a smooth anchor with the same
/// handle lengths, unless the path turns back there or the rounded path would stray from `original`
/// by more than `tol` (or than the refit already does).
fn smooth_seam(sp: &mut SubPath, original: &SubPath, tol: f64) {
    if !sp.closed {
        return;
    }
    let Some(a) = sp.anchors.first() else { return };
    let (Some(i), Some(o)) = (crate::fit::unit(a.p - a.h_in), crate::fit::unit(a.h_out - a.p)) else { return };
    if i.dot(o) < SMOOTH_CORNER_DEG.to_radians().cos() {
        return;
    }
    let Some(dir) = crate::fit::unit(i + o) else { return };
    let mut rounded = sp.clone();
    if let Some(r) = rounded.anchors.first_mut() {
        *r = Anchor::with_handles(a.p, a.p - dir * a.h_in.distance(a.p), a.p + dir * a.h_out.distance(a.p));
    }
    if seam_error(original, sp, &rounded, tol) <= tol.max(seam_error(original, sp, sp, tol)) {
        *sp = rounded;
    }
}

/// The seam indices are set by the fitted path. An original path with a different segment count
/// uses those same indices only when they exist in it.
fn seam_indices(segment_count: usize, fitted_count: usize) -> impl Iterator<Item = usize> {
    [0, fitted_count.saturating_sub(1)].into_iter().take(fitted_count.min(2)).filter(move |&index| {
        #[cfg(test)]
        tests::count_seam_index();
        index < segment_count
    })
}

/// How far the segments on either side of the start anchor of `fit` (a refit of the closed
/// `original` whose other segments match `before`) are from `original`, both ways: the largest
/// distance from those segments to `original`, and from the parts of `original` that `before`'s
/// segments there cover (within `tol`) to `fit`.
fn seam_error(original: &SubPath, before: &SubPath, fit: &SubPath, tol: f64) -> f64 {
    use kurbo::ParamCurveNearest;
    let n = fit.segment_count();
    if n == 0 || before.segment_count() != n || original.segment_count() == 0 {
        return f64::INFINITY;
    }
    let dist = |q: Point, sp: &SubPath, seam: bool| {
        let nearest = |j| sp.segment(j).nearest(q, 1e-9).distance_sq;
        let count = sp.segment_count();
        let squared = if seam {
            seam_indices(count, n).map(nearest).fold(f64::INFINITY, f64::min)
        } else {
            (1..count).filter(|&j| j + 1 != n).map(nearest).fold(f64::INFINITY, f64::min)
        };
        squared.sqrt()
    };
    let samples = |sp: &SubPath, seam_only: bool| {
        let mut pts = Vec::new();
        let mut add = |j| {
            let c = sp.segment(j);
            let m = ((measured_arclen(&PathSeg::Cubic(c), 1e-6) / (tol.max(1e-6) * 0.5)).ceil() as usize).clamp(4, 256);
            sample(&c, m, &mut pts, true);
        };
        if seam_only {
            seam_indices(sp.segment_count(), n).for_each(&mut add);
        } else {
            (0..sp.segment_count()).for_each(add);
        }
        pts
    };
    let all = |q: Point| dist(q, original, true).min(dist(q, original, false));
    let forward = samples(fit, true).into_iter().map(all).fold(0.0, f64::max);
    let back = samples(original, false)
        .into_iter()
        .filter(|&q| dist(q, before, true) <= tol)
        .map(|q| {
            let d = dist(q, fit, true);
            if d > tol { d.min(dist(q, fit, false)) } else { d }
        })
        .fold(0.0, f64::max);
    forward.max(back)
}

/// Remove anchors that can be deleted without changing the shape by more than `tolerance`
/// (collinear corner points, duplicate points, and curve joints that one cubic can replace).
pub fn remove_redundant_points(path: &PathData, tolerance: f64) -> PathData {
    let tol = tolerance.max(1e-9);
    let mut out = Vec::new();
    for sp in &path.subpaths {
        let mut segs = subpath_segs(sp);
        if segs.is_empty() {
            out.push(sp.clone());
            continue;
        }
        // Drop zero-length segments.
        segs.retain(|s| !(s.c.p0.distance(s.c.p3) < 1e-9 && s.c.p1.distance(s.c.p0) < 1e-9 && s.c.p2.distance(s.c.p0) < 1e-9));
        let min_segs = if sp.closed { 2 } else { 1 };
        // Joints are merged along the path in one pass (a merged segment is tried with the one
        // before it, then the next); the search below then only finds what a closed path's wrap
        // leaves. (Merging at the first joint of a dense line one at a time shifts the rest each time.)
        let total = segs.len();
        let mut merged = 0;
        let mut done: Vec<RedundantSegment> = Vec::with_capacity(total);
        for s in segs.drain(..) {
            done.push(RedundantSegment { seg: s, line_deviation: 0.0 });
            while done.len() >= 2 && total - merged > min_segs {
                let n = done.len();
                let Some(m) = merge_pair(&done[n - 2], &done[n - 1], tol) else { break };
                done.truncate(n - 1);
                done[n - 2] = m;
                merged += 1;
            }
        }
        let mut changed = true;
        while changed && done.len() > min_segs {
            changed = false;
            let n = done.len();
            let joints = if sp.closed { n } else { n - 1 };
            for j in 0..joints {
                let (i0, i1) = if sp.closed { ((j + n - 1) % n, j) } else { (j, j + 1) };
                if let Some(m) = merge_pair(&done[i0], &done[i1], tol) {
                    done[i0] = m;
                    done.remove(i1);
                    if sp.closed && i1 == 0 {
                        // The merged segment now starts the loop.
                        if let Some(last) = done.pop() {
                            done.insert(0, last);
                        }
                    }
                    changed = true;
                    break;
                }
            }
        }
        segs.extend(done.into_iter().map(|s| s.seg));
        if let Some(s) = segs_to_subpath(&segs, sp.closed) {
            out.push(s);
        }
    }
    PathData::new(out)
}

struct RedundantSegment {
    seg: Seg,
    // A bound on the displacement of the original straight segments from this chord.
    line_deviation: f64,
}

fn merge_pair(a: &RedundantSegment, b: &RedundantSegment, tol: f64) -> Option<RedundantSegment> {
    let prior = a.line_deviation.max(b.line_deviation);
    let (a, b) = (&a.seg, &b.seg);
    if a.line && b.line {
        let chord = b.c.p3 - a.c.p0;
        let len = chord.hypot();
        if len < 1e-12 {
            return None;
        }
        let mid = a.c.p3 - a.c.p0;
        let along = mid.dot(chord) / len;
        // Both old chords lie within the joint's perpendicular distance of the new
        // chord, provided the joint projects onto it. Add the earlier displacement
        // bound so deleting several nearby joints cannot compound the tolerance.
        let line_deviation = prior + (mid.cross(chord) / len).abs();
        return (line_deviation <= tol && along >= 0.0 && along <= len).then(|| RedundantSegment { seg: Seg::line(a.c.p0, b.c.p3), line_deviation });
    }
    // Only merge across (near-)smooth joints.
    if end_tangent(&a.c).dot(start_tangent(&b.c)) < 0.99 {
        return None;
    }
    let mut pts = Vec::new();
    sample(&a.c, 16, &mut pts, true);
    sample(&b.c, 16, &mut pts, false);
    let (c, err, _) = fit_single(&pts, start_tangent(&a.c), end_tangent(&b.c));
    (err <= tol).then_some(RedundantSegment { seg: Seg { c, line: false }, line_deviation: 0.0 })
}

/// Remove anchor `index` without opening the path (the Delete Anchor Point tool and Object → Path
/// → Remove Anchor Points). Its neighbours keep their handle directions and their facing handles
/// are refitted so one cubic follows the two segments that met there; two straight segments
/// become one. Removing an end of an open path drops its segment. Returns false, leaving `sp`
/// alone, when `index` is out of range.
pub fn remove_anchor(sp: &mut SubPath, index: usize) -> bool {
    let n = sp.anchors.len();
    if index >= n {
        return false;
    }
    if (sp.closed || (index > 0 && index + 1 < n)) && n >= 3 {
        refit_across(&mut sp.anchors, (index + n - 1) % n, index, (index + 1) % n);
    }
    #[cfg(test)]
    tests::count_moves(n - index - 1);
    sp.anchors.remove(index);
    if !sp.closed {
        // A new end has nothing beyond it.
        if let Some(a) = sp.anchors.first_mut() {
            a.h_in = a.p;
        }
        if let Some(a) = sp.anchors.last_mut() {
            a.h_out = a.p;
        }
    }
    if sp.anchors.len() < 3 {
        sp.closed = sp.closed && sp.anchors.len() == 2 && sp.anchors.iter().any(|a| a.has_in() || a.has_out());
    }
    true
}

/// Refit the facing handles of anchors `pi` and `ni` so one cubic follows the two segments that
/// meet at anchor `index` between them ([`remove_anchor`]). Two straight segments are left as
/// they are, and so are the handles when the fit is not finite.
fn refit_across(anchors: &mut Anchors, pi: usize, index: usize, ni: usize) {
    let (Some(&a), Some(&b), Some(&c)) = (anchors.get(pi), anchors.get(index), anchors.get(ni)) else { return };
    let line = |a: &Anchor, b: &Anchor| !a.has_out() && !b.has_in();
    if line(&a, &b) && line(&b, &c) {
        return;
    }
    let (left, right) = (CubicBez::new(a.p, a.h_out, b.h_in, b.p), CubicBez::new(b.p, b.h_out, c.h_in, c.p));
    const N: usize = 16;
    let mut pts = Vec::with_capacity(2 * N + 1);
    sample(&left, N, &mut pts, true);
    sample(&right, N, &mut pts, false);
    let (t0, t1) = (start_tangent(&left), end_tangent(&right));
    // The new curve passes the removed point at some parameter k: the left samples sit at k·i/N,
    // the right ones at k + (1 − k)·i/N. Search k for the closest fit.
    let fit = |k: f64| {
        let u = (0..=N).map(|i| k * i as f64 / N as f64).chain((1..=N).map(|i| k + (1.0 - k) * i as f64 / N as f64)).collect();
        fit_single_from(&pts, u, t0, t1)
    };
    let (curve, _, _) = golden_min(fit, 0.0, 1.0);
    if curve.p1.is_finite() && curve.p2.is_finite() {
        anchors[pi].h_out = curve.p1;
        anchors[ni].h_in = curve.p2;
    }
}

/// [`remove_anchor`] for each of `indexes`, the last first, with the same result, moving each
/// anchor that stays at most once: removing many anchors from a long subpath one at a time shifts
/// the rest of it each time. Indexes out of range and repeats are skipped. Returns how many
/// anchors were removed.
pub fn remove_anchors(sp: &mut SubPath, indexes: &[usize]) -> usize {
    let total = sp.anchors.len();
    let mut targets: Vec<usize> = indexes.iter().copied().filter(|&i| i < total).collect();
    targets.sort_unstable_by(|a, b| b.cmp(a));
    targets.dedup();
    if targets.is_empty() {
        return 0;
    }
    // Every anchor below the one being removed is still there, so it keeps its index, the one
    // before it is `index - 1` and the first one left is anchor 0 until anchor 0 itself goes.
    let mut gone = vec![false; total];
    let mut len = total;
    let mut last = total - 1;
    // The lowest anchor removed so far and the first one left after it.
    let (mut lowest, mut after_lowest) = (total, None);
    for &index in &targets {
        let next = if index + 1 < lowest { Some(index + 1) } else { after_lowest };
        if (sp.closed || (index > 0 && next.is_some())) && len >= 3 {
            let pi = if index > 0 { index - 1 } else { last };
            refit_across(&mut sp.anchors, pi, index, next.unwrap_or(0));
        }
        gone[index] = true;
        len -= 1;
        (lowest, after_lowest) = (index, next);
        if next.is_none() {
            last = index.saturating_sub(1);
        }
        if len == 0 {
            continue;
        }
        let first = if index > 0 { 0 } else { next.unwrap_or(0) };
        if !sp.closed {
            // A new end has nothing beyond it.
            if let Some(a) = sp.anchors.get_mut(first) {
                a.h_in = a.p;
            }
            if let Some(a) = sp.anchors.get_mut(last) {
                a.h_out = a.p;
            }
        }
        if len < 3 {
            let ends = [first, last].map(|i| sp.anchors.get(i).is_some_and(|a| a.has_in() || a.has_out()));
            sp.closed = sp.closed && len == 2 && (ends[0] || ends[1]);
        }
    }
    if len == 0 {
        sp.closed = false;
    }
    let mut kept = 0;
    for (i, &g) in gone.iter().enumerate() {
        if !g {
            if kept != i {
                sp.anchors[kept] = sp.anchors[i];
                #[cfg(test)]
                tests::count_moves(1);
            }
            kept += 1;
        }
    }
    sp.anchors.truncate(kept);
    targets.len()
}

/// The fit `f` (curve, error, worst point) with the least error for an argument in `[a, b]`, by a
/// golden-section search (a bounded number of steps).
fn golden_min(f: impl Fn(f64) -> (CubicBez, f64, usize), mut a: f64, mut b: f64) -> (CubicBez, f64, usize) {
    const R: f64 = 0.618_033_988_749_895;
    let (mut x1, mut x2) = (b - R * (b - a), a + R * (b - a));
    let (mut f1, mut f2) = (f(x1), f(x2));
    for _ in 0..40 {
        // A NaN error never wins.
        if f1.1 < f2.1 || f2.1.is_nan() {
            (b, x2, f2) = (x2, x1, f1);
            x1 = b - R * (b - a);
            f1 = f(x1);
        } else {
            (a, x1, f1) = (x1, x2, f2);
            x2 = a + R * (b - a);
            f2 = f(x2);
        }
    }
    if f1.1 <= f2.1 { f1 } else { f2 }
}

/// Object → Path → Add Anchor Points: one new anchor at the middle (t = 0.5) of every segment.
pub fn add_anchor_points(path: &PathData) -> PathData {
    let mut out = path.clone();
    for sp in &mut out.subpaths {
        let n = sp.segment_count();
        if n == 0 {
            continue;
        }
        // Built in one pass (inserting into the middle of the vector shifts the rest each time):
        // anchor k lands at 2k and the new anchor of segment k at 2k + 1.
        let mut v = Vec::with_capacity(sp.anchors.len() * 2);
        for (k, a) in sp.anchors.iter().enumerate() {
            v.push(*a);
            if k < n {
                v.push(*a);
            }
        }
        for seg in 0..n {
            if sp.segment_is_line(seg) {
                v[2 * seg + 1] = Anchor::corner(sp.segment_point(seg, 0.5));
            } else {
                let c = sp.segment(seg);
                let (l, r) = (c.subsegment(0.0..0.5), c.subsegment(0.5..1.0));
                let at = (2 * seg + 2) % v.len();
                v[2 * seg].h_out = l.p1;
                v[at].h_in = r.p2;
                v[2 * seg + 1] = Anchor { p: l.p3, h_in: l.p2, h_out: r.p1, kind: AnchorKind::Smooth };
            }
        }
        sp.anchors = v.into();
    }
    out
}

/// Axis for [`average`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AverageAxis {
    /// Align on a common horizontal line (same y).
    Horizontal,
    /// Align on a common vertical line (same x).
    Vertical,
    /// Collapse to the common centroid.
    Both,
}

/// Object → Path → Average: move the selected anchors `(subpath, anchor)` (with their handles)
/// to their average position along `axis`.
pub fn average(path: &PathData, selection: &[(usize, usize)], axis: AverageAxis) -> PathData {
    let mut out = path.clone();
    let pts: Vec<Point> = selection.iter().filter_map(|&(s, a)| path.subpaths.get(s).and_then(|sp| sp.anchors.get(a)).map(|a| a.p)).collect();
    if pts.is_empty() {
        return out;
    }
    let c = pts.iter().fold(Vec2::ZERO, |acc, p| acc + p.to_vec2()) / pts.len() as f64;
    for &(s, a) in selection {
        if let Some(an) = out.anchor_mut(s, a) {
            let d = match axis {
                AverageAxis::Horizontal => Vec2::new(0.0, c.y - an.p.y),
                AverageAxis::Vertical => Vec2::new(c.x - an.p.x, 0.0),
                AverageAxis::Both => c - an.p.to_vec2(),
            };
            an.translate(d);
        }
    }
    out
}

/// Object → Path → Join. Open subpaths of all inputs are joined nearest-endpoint-first into one
/// open path (endpoints closer than `tolerance` are merged into a single anchor, otherwise a
/// straight segment connects them). A single open subpath is closed instead. Closed subpaths
/// pass through unchanged.
pub fn join(paths: &[PathData], tolerance: f64) -> PathData {
    join_within(paths, tolerance, MAX_JOIN_WORK)
}

/// [`join`] with the work it may spend given.
fn join_within(paths: &[PathData], tolerance: f64, max_work: usize) -> PathData {
    let mut closed: Vec<SubPath> = Vec::new();
    let mut open: Vec<SubPath> = Vec::new();
    for p in paths {
        for sp in &p.subpaths {
            if sp.closed || sp.anchors.len() < 2 {
                if !sp.anchors.is_empty() {
                    closed.push(sp.clone());
                }
            } else {
                open.push(sp.clone());
            }
        }
    }
    if open.len() == 1
        && let Some(mut sp) = open.pop()
    {
        let ends_meet = sp.anchors.len() > 2 && end_point(&sp, false).zip(end_point(&sp, true)).is_some_and(|(a, b)| a.distance(b) <= tolerance);
        if ends_meet
            && let Some(last) = sp.anchors.pop()
            && let Some(f) = sp.anchors.first_mut()
        {
            *f = Anchor::with_handles(f.p, last.h_in, f.h_out);
        } else {
            if let Some(f) = sp.anchors.first_mut() {
                f.h_in = f.p;
            }
            if let Some(l) = sp.anchors.last_mut() {
                l.h_out = l.p;
            }
        }
        sp.closed = true;
        closed.push(sp);
        return PathData::new(closed);
    }
    // Work left for the search and for turning paths round, in endpoint pairs and anchors. Every join looks at the
    // endpoints still open and may turn a path as long as the one built: a thousand open paths cost millions of
    // steps and a hundred thousand cost billions, so past this the rest are joined in the order given.
    let mut work = max_work;
    while open.len() > 1 {
        // Find the closest pair of endpoints on different subpaths. Past this many subpaths every
        // pair at every merge is too much (cubic): the first one is joined to its nearest.
        const SEARCH_ALL: usize = 200;
        let first_only = open.len() > SEARCH_ALL;
        let cost = if first_only { 4 * open.len() } else { 2 * open.len() * open.len() };
        let Some(left) = work.checked_sub(cost) else {
            // Out of work: the paths left are joined in the order given, each to the end of the one built.
            let mut rest = open.split_off(1).into_iter();
            if let Some(a) = open.first_mut() {
                for b in rest.by_ref() {
                    let near = |ej| end_point(a, true).zip(end_point(&b, ej)).map_or(f64::INFINITY, |(p, q)| p.distance(q));
                    let (to_last, to_first) = (near(true), near(false));
                    let ej = to_last < to_first;
                    join_pair(a, b, if ej { to_last } else { to_first }, true, ej, tolerance);
                }
            }
            break;
        };
        work = left;
        let mut best = (f64::INFINITY, 0, 0, false, false);
        for i in 0..if first_only { 1 } else { open.len() } {
            for j in (i + 1)..open.len() {
                for ei in [false, true] {
                    for ej in [false, true] {
                        let (Some(pi), Some(pj)) = (end_point(&open[i], ei), end_point(&open[j], ej)) else { continue };
                        let d = pi.distance(pj);
                        if d < best.0 {
                            best = (d, i, j, ei, ej);
                        }
                    }
                }
            }
        }
        let (d, i, j, ei, ej) = best;
        let turns = if ei { 0 } else { open[i].anchors.len() } + if ej { open[j].anchors.len() } else { 0 };
        let Some(left) = work.checked_sub(turns) else {
            // Take the same linear fallback on the next iteration, before disturbing the selection.
            work = 0;
            continue;
        };
        work = left;
        let b = open.remove(j);
        join_pair(&mut open[i], b, d, ei, ej, tolerance);
    }
    closed.extend(open);
    PathData::new(closed)
}

/// Joins `b` to the end of `a`, after turning `a` round unless `a_end` (its last anchor is the one joined) and `b`
/// round when it is its last anchor (`b_end`) that is joined: the two anchors join as one when `d`, the distance
/// between them, is within `tolerance`, and by a straight segment otherwise.
fn join_pair(a: &mut SubPath, mut b: SubPath, d: f64, a_end: bool, b_end: bool, tolerance: f64) {
    if !a_end {
        a.reverse();
    }
    if b_end {
        b.reverse();
    }
    if d <= tolerance && !b.anchors.is_empty() {
        let first = b.anchors.remove(0);
        if let Some(l) = a.anchors.last_mut() {
            *l = Anchor::with_handles(l.p, l.h_in, first.h_out);
        }
    } else {
        if let Some(l) = a.anchors.last_mut() {
            l.h_out = l.p;
        }
        if let Some(f) = b.anchors.first_mut() {
            f.h_in = f.p;
        }
    }
    a.anchors.extend(b.anchors);
}

/// The work [`join`] may spend on searching and turning paths round, in endpoint pairs and anchors: a hundred open
/// paths of a hundred anchors are joined by far less, the search by under a million.
const MAX_JOIN_WORK: usize = 1 << 26;

/// Most cells [`split_into_grid`] makes: VectorCraft's engine allows 500 rows by 500 columns.
pub const MAX_GRID_CELLS: usize = 500 * 500;

/// Object → Path → Split Into Grid: `rows × cols` rectangles filling `rect` with a gutter between
/// the rows and one between the columns (row-major, top-left first). No cells when they would have
/// no size, and none past [`MAX_GRID_CELLS`] cells.
pub fn split_into_grid(rect: Rect, rows: usize, cols: usize, (row_gutter, col_gutter): (f64, f64)) -> Vec<PathData> {
    if rows == 0 || cols == 0 {
        return Vec::new();
    }
    let w = (rect.width() - col_gutter * (cols as f64 - 1.0)) / cols as f64;
    let h = (rect.height() - row_gutter * (rows as f64 - 1.0)) / rows as f64;
    // Written so that a size that is not a number gives no cells either.
    if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
        return Vec::new();
    }
    let Some(cells) = rows.checked_mul(cols).filter(|&n| n <= MAX_GRID_CELLS) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(cells);
    for r in 0..rows {
        for c in 0..cols {
            let x = rect.x0 + c as f64 * (w + col_gutter);
            let y = rect.y0 + r as f64 * (h + row_gutter);
            out.push(PathData::single(SubPath::polyline(
                &[Point::new(x, y), Point::new(x + w, y), Point::new(x + w, y + h), Point::new(x, y + h)],
                true,
            )));
        }
    }
    out
}

/// The first (`last == false`) or last anchor point of a subpath.
fn end_point(sp: &SubPath, last: bool) -> Option<Point> {
    if last { sp.anchors.last() } else { sp.anchors.first() }.map(|a| a.p)
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    #[test]
    fn bulk_anchor_midpoints_stay_on_level_lines() {
        let mut rounded = false;
        for y in [0.3, 1.2, 90.3] {
            let sp = SubPath::polyline(&[Point::new(0.0, y), Point::new(100.0, y)], false);
            rounded |= sp.segment(0).eval(0.5).y != y;
            let out = add_anchor_points(&PathData::single(sp));
            assert_eq!(out.subpaths[0].anchors[1], Anchor::corner(Point::new(50.0, y)));
        }
        assert!(rounded, "the cubic formula alone kept every height");
    }

    thread_local! {
        static FLOW_CELLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        static FLOW_MEANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        static SEAM_INDICES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    pub(super) fn count_flow_cells() {
        FLOW_CELLS.set(FLOW_CELLS.get() + 1);
    }

    pub(super) fn count_flow_means() {
        FLOW_MEANS.set(FLOW_MEANS.get() + 1);
    }

    pub(super) fn count_seam_index() {
        SEAM_INDICES.set(SEAM_INDICES.get() + 1);
    }

    /// Past its work limit, join takes the paths left in the order given: still one open path through every anchor,
    /// and the same one where the nearest ends are the next path's.
    #[test]
    fn join_past_its_work_limit_joins_the_rest_in_order() {
        let n = 3000usize;
        let paths: Vec<PathData> = (0..n)
            .map(|k| PathData::new(vec![SubPath::polyline(&[Point::new(2.0 * k as f64, 0.0), Point::new(2.0 * k as f64 + 1.0, 0.0)], false)]))
            .collect();
        let exact = join_within(&paths, 0.0, usize::MAX);
        assert_eq!(exact.subpaths.len(), 1);
        for work in [0, 20_000, 1 << 20] {
            let cut = join_within(&paths, 0.0, work);
            assert_eq!(cut, exact, "work {work}");
        }
        // The same paths in a scrambled order: every path is still joined, none is lost.
        let mut scrambled = paths.clone();
        scrambled.reverse();
        scrambled.swap(0, n / 2);
        let cut = join_within(&scrambled, 0.0, 0);
        assert_eq!(cut.subpaths.len(), 1);
        assert_eq!(cut.subpaths[0].anchors.len(), 2 * n);
    }

    #[test]
    fn closed_path_seam_error_visits_only_candidate_seam_indices() {
        let n = 500usize;
        let points: Vec<_> = (0..n)
            .map(|i| {
                let angle = i as f64 * std::f64::consts::TAU / n as f64;
                Point::new(100.0 * angle.cos(), 100.0 * angle.sin())
            })
            .collect();
        let path = SubPath::polyline(&points, true);
        SEAM_INDICES.set(0);
        let error = seam_error(&path, &path, &path, 2.0);
        assert!(error <= 2.0, "an unchanged outline stays within the seam tolerance: {error}");
        let visits = SEAM_INDICES.get();
        assert!(visits <= 32 * n, "seam-only searches visited {visits} indices for {n} segments");
    }

    #[test]
    fn seam_indices_keep_the_fitted_count_when_original_count_differs() {
        assert_eq!(seam_indices(5, 3).collect::<Vec<_>>(), [0, 2]);
        assert_eq!(seam_indices(2, 5).collect::<Vec<_>>(), [0]);
        assert_eq!(seam_indices(4, 1).collect::<Vec<_>>(), [0]);
        assert_eq!(seam_indices(0, 5).count(), 0);
    }

    #[test]
    fn low_flow_only_visits_the_grid_cells_needed_by_a_short_open_run() {
        let flow = smooth_flow(1.0);
        let points = [Point::ZERO, Point::new(40.0, 1.0), Point::new(80.0, 0.0)];
        FLOW_CELLS.set(0);
        let (out, _) = flow_open(&points, flow).unwrap();
        assert!(out[1].y < points[1].y, "the bend is still smoothed");
        let visited = FLOW_CELLS.get();
        assert!(visited <= 2 * points.len() + 6, "visited {visited} cells for {} samples", points.len());

        let straight = [points[0], points[0].lerp(points[2], 0.25), points[2]];
        FLOW_CELLS.set(0);
        let (out, directions) = flow_open(&straight, flow).unwrap();
        assert_eq!(out, straight);
        assert_eq!(directions, [Some(Vec2::new(1.0, 0.0)); 2]);
        assert_eq!(FLOW_CELLS.get(), 0);
    }

    /// The samples of a closed 80 × 50 rectangle with `per_side` of them on each side, the first at a
    /// corner and again at the end.
    fn rectangle_samples(per_side: usize) -> Vec<Point> {
        let corners = [Point::ZERO, Point::new(80.0, 0.0), Point::new(80.0, 50.0), Point::new(0.0, 50.0), Point::ZERO];
        let mut pts = vec![Point::ZERO];
        for side in corners.windows(2) {
            pts.extend((1..=per_side).map(|k| side[0].lerp(side[1], k as f64 / per_side as f64)));
        }
        pts
    }

    #[test]
    fn low_flow_only_visits_the_grid_cells_needed_by_a_short_closed_loop() {
        // The grid has its most cells, 65,536. One sample a side reads the means one by one, and 256
        // read them all.
        let flow = smooth_flow(1.0);
        assert_eq!(flow_steps(flow), FLOW_GRID_MAX);
        for (per_side, most_means) in [(1, 640), (256, FLOW_GRID_MAX)] {
            let points = rectangle_samples(per_side);
            FLOW_CELLS.set(0);
            FLOW_MEANS.set(0);
            let out = flow_loop(&points, flow).unwrap();
            assert!(out[0].x > 0.0 && out[0].y > 0.0, "the corner is still rounded: {:?}", out[0]);
            let (cells, means) = (FLOW_CELLS.get(), FLOW_MEANS.get());
            assert!(cells <= 2 * points.len(), "visited {cells} cells for {} samples", points.len());
            assert!(means <= most_means, "found {means} means for {} samples", points.len());
        }
    }

    /// [`flow_loop`] with every cell of its grid found and summed one by one.
    fn flow_loop_cell_by_cell(pts: &[Point], flow: f64) -> Vec<Point> {
        let (s, total) = arc_lengths(pts).unwrap();
        let v: Vec<Vec2> = pts.iter().map(|&p| p - pts[0]).collect();
        let integral = running_integral(&s, &v).unwrap();
        let round = |x: f64| {
            let turns = (x / total).floor();
            integral[pts.len() - 1] * turns + integral_to(&s, &v, &integral, x - turns * total)
        };
        let m = flow_steps(flow);
        let h = total / m as f64;
        let mean: Vec<Vec2> = (0..m).map(|k| (round((k as f64 + 0.5) * h) - round((k as f64 - 0.5) * h)) / h).collect();
        let taps = gaussian_taps(flow * m as f64);
        let angle = |k: usize| std::f64::consts::TAU * k as f64 / m as f64;
        let lost = 1.0 - taps[0] - taps.iter().enumerate().skip(1).map(|(t, w)| 2.0 * w * angle(t).cos()).sum::<f64>();
        let cos: Vec2 = mean.iter().enumerate().map(|(k, &p)| p * angle(k).cos()).sum();
        let sin: Vec2 = mean.iter().enumerate().map(|(k, &p)| p * angle(k).sin()).sum();
        let at = |k: usize| {
            let around = |t: usize| mean[(k + t) % m] + mean[(k + m * (1 + t / m) - t) % m];
            let near = taps.iter().enumerate().skip(1).fold(mean[k % m] * taps[0], |acc, (t, &w)| acc + around(t) * w);
            near + (cos * angle(k).cos() + sin * angle(k).sin()) * (2.0 / m as f64 * lost)
        };
        let mut out: Vec<Point> = s
            .iter()
            .map(|si| {
                let k = ((si / h) as usize).min(m - 1);
                pts[0] + at(k).lerp(at(k + 1), si / h - k as f64)
            })
            .collect();
        out[pts.len() - 1] = out[0];
        out
    }

    #[test]
    fn loops_smoothed_on_the_cells_they_need_come_out_as_on_the_whole_grid() {
        let mut seed = 3u64;
        // Loops of random samples, some of them repeated or a tiny step apart.
        let mut loops: Vec<Vec<Point>> = [3usize, 6, 30, 200]
            .iter()
            .map(|&n| {
                let mut pts: Vec<Point> = Vec::new();
                for k in 0..n {
                    let step = [100.0, 1e-9, 0.0][if k % 5 == 3 { 1 + k % 2 } else { 0 }];
                    let from = pts.last().copied().unwrap_or(Point::new(300.0, -200.0));
                    pts.push(from + Vec2::new(next(&mut seed) - 0.5, next(&mut seed) - 0.5) * step);
                }
                pts.push(pts[0]);
                pts
            })
            .collect();
        loops.push(rectangle_samples(1));
        loops.push(rectangle_samples(256));
        for pts in &loops {
            let (_, total) = arc_lengths(pts).unwrap();
            for level in [0.5, 3.0, 20.0, 50.0, 100.0] {
                let flow = smooth_flow(level);
                let (got, want) = (flow_loop(pts, flow).unwrap(), flow_loop_cell_by_cell(pts, flow));
                assert_eq!(got.len(), want.len());
                for (i, (p, q)) in got.iter().zip(&want).enumerate() {
                    assert!(p.distance(*q) <= 1e-11 * total, "{} samples, level {level}, sample {i}: {p:?} for {q:?}", pts.len());
                }
            }
        }
    }

    #[test]
    fn subcell_smooth_level_keeps_repeated_square_samples() {
        let square = [Point::ZERO, Point::new(1.0, 0.0), Point::new(1.0, 1.0), Point::new(0.0, 1.0)];
        // Repeating the square puts its corners just a few cells apart even on the finest grid.
        let mut pts = square.repeat(4096);
        pts.push(Point::ZERO);
        assert_eq!(flow_loop(&pts, smooth_flow(1e-6)).unwrap(), flow_loop(&pts, smooth_flow(0.0)).unwrap());
    }

    #[test]
    fn simplify_tracking_preserves_geometry() {
        let points =
            [Point::ZERO, Point::new(10.0, 0.2), Point::new(20.0, 0.0), Point::new(20.0, 0.0), Point::new(20.0, 20.0), Point::new(0.0, 20.0)];
        let curves = vec![
            Anchor::with_handles(Point::ZERO, Point::new(-5.0, 10.0), Point::new(5.0, 10.0)),
            Anchor::with_handles(Point::new(20.0, 0.0), Point::new(15.0, 10.0), Point::new(25.0, -10.0)),
            Anchor::with_handles(Point::new(40.0, 0.0), Point::new(35.0, -10.0), Point::new(45.0, 10.0)),
        ];
        let paths = [
            PathData::single(SubPath::polyline(&points, false)),
            PathData::single(SubPath::polyline(&points, true)),
            PathData::single(SubPath::new(curves.clone(), false)),
            PathData::single(SubPath::new(curves, true)),
            PathData::single(SubPath::new(
                vec![
                    Anchor::with_handles(Point::ZERO, Point::new(-10.0, 0.0), Point::new(10.0, 0.0)),
                    Anchor::with_handles(Point::ZERO, Point::new(0.0, 10.0), Point::new(0.0, -10.0)),
                ],
                true,
            )),
            PathData::single(SubPath::polyline(&[Point::ZERO; 4], true)),
        ];
        for (i, path) in paths.iter().enumerate() {
            for level in [0.0, 30.0, 100.0] {
                assert_eq!(smooth_level(path, level), smooth_level_with_origin(path, level).path, "path {i}, level {level}");
            }
            for tolerance in [0.01, 1.0, 100.0] {
                for straight_lines in [false, true] {
                    for smooth in [0.0, 2.0] {
                        let opts = SimplifyOptions { tolerance, straight_lines, smooth, ..Default::default() };
                        assert_eq!(simplify_with(path, &opts), simplify_with_origin(path, &opts).path, "path {i}, {opts:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn curve_refit_maps_coincident_joints_by_source_sample() {
        let points = [Point::ZERO, Point::ZERO, Point::new(100.0, 0.0), Point::ZERO, Point::new(100.0, 0.0), Point::ZERO];
        let run: Vec<_> = points.windows(2).map(|p| Seg::line(p[0], p[1])).collect();
        let part: Vec<_> = run.iter().enumerate().map(|(source, segment)| (segment, 1, source)).collect();
        let mut result = Vec::new();
        let mut origin = RunOrigins { track: true, ..Default::default() };
        let opts = SimplifyOptions { tolerance: 1.0, ..Default::default() };
        refit_part(&part, &opts, 0.0, None, [false; 2], &mut result, &mut origin).unwrap();
        let old = segs_to_subpath(&run, false).unwrap();
        let new = segs_to_subpath(&result, false).unwrap();
        assert!(new.anchors.len() < old.anchors.len());
        let mut kept = BTreeMap::new();
        record_origins(&old, &new, 0, origin.resolve(&run, &result), Some(&mut kept));
        let joint = kept.get(&3).copied().unwrap();
        assert!(joint > 0 && joint + 1 < new.anchors.len());
        assert_eq!(new.anchors.get(joint).map(|a| a.p), Some(Point::ZERO));
        assert!(!kept.contains_key(&1));
    }

    #[test]
    fn curve_refit_keeps_corner_origin_after_nearby_joint_sample() {
        let points = [Point::new(-100.0, 0.0), Point::new(-1e-13, 0.0), Point::ZERO, Point::new(0.0, 100.0)];
        let run: Vec<_> = points.windows(2).map(|p| Seg::line(p[0], p[1])).collect();
        let part: Vec<_> = run.iter().enumerate().map(|(source, segment)| (segment, 1, source)).collect();
        let mut result = Vec::new();
        let mut origin = RunOrigins { track: true, ..Default::default() };
        let opts = SimplifyOptions { tolerance: 1.0, ..Default::default() };
        refit_part(&part[..2], &opts, 0.0, None, [false; 2], &mut result, &mut origin).unwrap();
        let corner = result.len();
        assert_eq!(result.last().map(|s| s.c.p3), Some(points[1]));
        assert_eq!(origin.anchors.get(&2), Some(&corner));
        assert!(!origin.anchors.contains_key(&1));
        refit_part(&part[2..], &opts, 0.0, None, [false; 2], &mut result, &mut origin).unwrap();
        let old = segs_to_subpath(&run, false).unwrap();
        let new = segs_to_subpath(&result, false).unwrap();
        assert_eq!(new.anchors.get(corner).map(|a| a.p), Some(points[2]));
        let mut kept = BTreeMap::new();
        record_origins(&old, &new, 0, origin.resolve(&run, &result), Some(&mut kept));
        assert_eq!(kept.get(&2), Some(&corner));
        assert!(!kept.contains_key(&1));
    }

    #[test]
    fn curve_refit_maps_the_surviving_corner_after_a_collapsed_span() {
        let points = [Point::ZERO, Point::new(0.0, 10.0), Point::new(1e-13, 10.0), Point::new(1e-13, 20.0)];
        let old = SubPath::polyline(&points, false);
        let opts = SimplifyOptions::default();
        let mut kept = BTreeMap::new();
        let new = refit_subpath(&old, &opts, 0.0, Some(&mut kept)).unwrap();
        assert!(new.anchors.len() < old.anchors.len());
        let corner = *kept.get(&2).unwrap();
        assert_eq!(new.anchors.get(corner).map(|a| a.p), Some(points[2]));
        assert!(!kept.contains_key(&1));

        let mut partial = points.to_vec();
        partial.push(Point::new(10.0, 20.0));
        let partial = SubPath::polyline(&partial, false);
        let (new, _, kept) = simplify_runs(&partial, &[true, true, true, false], &opts, 0.0);
        let corner = kept.iter().find_map(|&(old, new)| (old == 2).then_some(new)).unwrap();
        assert_eq!(new.anchors.get(corner).map(|a| a.p), Some(points[2]));
        assert!(!kept.iter().any(|&(old, _)| old == 1));
    }

    #[test]
    fn curve_refit_maps_the_surviving_corner_after_two_collapsed_spans() {
        let points = [Point::ZERO, Point::new(0.0, 10.0), Point::new(1e-13, 10.0), Point::new(1e-13, 10.0), Point::new(1e-13, 20.0)];
        let mut old = SubPath::polyline(&points, false);
        let handle = Point::new(1e-13, 10.0 + 1.1e-12);
        old.anchors[2].h_out = handle;
        old.anchors[3].h_in = handle;
        let opts = SimplifyOptions::default();
        let run = subpath_segs(&old);
        // The tiny loop's vertical handles separate it from the short horizontal span at the default corner threshold.
        assert!((1..run.len()).all(|i| turn_deg(&run[i - 1], &run[i]) > opts.corner_angle_deg));
        // The short horizontal span and the following loop each refit to no segments.
        for span in [&run[1..2], &run[2..3]] {
            assert!(simplify_run_with_origin(span, &opts, MAX_RUN_SAMPLES, None, 0.0, true).unwrap().0.is_empty());
        }
        let mut kept = BTreeMap::new();
        let new = refit_subpath(&old, &opts, 0.0, Some(&mut kept)).unwrap();
        assert_eq!(new.segment_count(), 2);
        let corner = *kept.get(&3).unwrap();
        assert_eq!(new.anchors.get(corner).map(|a| a.p), Some(points[3]));
        assert!(!kept.contains_key(&1));
        assert!(!kept.contains_key(&2));

        kept.clear();
        record_origins(&old, &new, 0, BTreeMap::from([(1, corner), (2, corner), (3, corner)]), Some(&mut kept));
        assert_eq!(kept.get(&3), Some(&corner));
        assert!(!kept.contains_key(&1));
        assert!(!kept.contains_key(&2));

        let mut partial = old.clone();
        partial.anchors.push(Anchor::corner(Point::new(10.0, 20.0)));
        let (new, _, kept) = simplify_runs(&partial, &[true, true, true, true, false], &opts, 0.0);
        let corner = kept.iter().find_map(|&(old, new)| (old == 3).then_some(new)).unwrap();
        assert_eq!(new.anchors.get(corner).map(|a| a.p), Some(points[3]));
        assert!(!kept.iter().any(|&(old, _)| old == 1 || old == 2));
    }

    #[test]
    fn refitted_key_uses_only_exact_coincident_sources_in_its_subpath() {
        let original = PathData::new(vec![
            SubPath::polyline(&[Point::ZERO, Point::ZERO, Point::new(1e-13, 0.0)], false),
            SubPath::polyline(&[Point::ZERO, Point::ZERO], false),
        ]);
        let mut fitted = SimplifiedPart {
            path: PathData::single(SubPath::polyline(&[Point::ZERO, Point::new(10.0, 0.0)], false)),
            segments: BTreeSet::new(),
            anchors: AnchorOrigins::from([((0, 1), (0, 0))]),
        };
        assert_eq!(refitted_key_anchor(&original, &fitted, (0, 0)), Some((0, 0)));
        assert_eq!(refitted_key_anchor(&original, &fitted, (0, 2)), None);
        assert_eq!(refitted_key_anchor(&original, &fitted, (1, 0)), None);
        fitted.anchors.insert((0, 0), (0, 1));
        assert_eq!(refitted_key_anchor(&original, &fitted, (0, 0)), Some((0, 1)));
        fitted.anchors.remove(&(0, 0));
        fitted.anchors.insert((0, 1), (0, 1));
        assert_eq!(refitted_key_anchor(&original, &fitted, (0, 0)), None);
        fitted.anchors = AnchorOrigins::from([((1, 1), (0, 0))]);
        assert_eq!(refitted_key_anchor(&original, &fitted, (1, 0)), Some((0, 0)));
    }

    #[test]
    fn curve_refit_maps_either_coincident_anchor_at_a_collapsed_closed_seam() {
        let points = [Point::ZERO, Point::ZERO, Point::new(100.0, 0.0), Point::new(100.0, 100.0), Point::new(0.0, 100.0)];
        let old = SubPath::polyline(&points, true);
        let mut kept = BTreeMap::new();
        let new = refit_subpath(&old, &SimplifyOptions::default(), 0.0, Some(&mut kept)).unwrap();
        assert!(new.closed);
        assert_eq!(new.anchors.len() + 1, old.anchors.len());
        assert_eq!(new.anchors[0].p, points[1]);
        assert!([0, 1].into_iter().any(|i| kept.get(&i) == Some(&0)));
        let anchors: AnchorOrigins = kept.into_iter().map(|(old, new)| ((0, old), (0, new))).collect();
        let fitted = SimplifiedPart { path: PathData::single(new), segments: BTreeSet::new(), anchors };
        let original = PathData::single(old);
        for i in [0, 1] {
            assert_eq!(refitted_key_anchor(&original, &fitted, (0, i)), Some((0, 0)));
            assert_eq!(fitted.path.subpaths[0].anchors[0].p, points[i]);
        }
    }

    std::thread_local! {
        /// Anchors moved within a subpath's anchor list by [`remove_anchor`] and [`remove_anchors`].
        static MOVES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    pub(super) fn count_moves(n: usize) {
        MOVES.set(MOVES.get() + n);
    }

    std::thread_local! {
        /// Calls of [`places_along`], each a search of every segment of the path before the refit.
        static PLACES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// Places that [`place_of`] compared with the way through a candidate.
        static MATCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// Calls of [`pass_at`].
        static PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    pub(super) fn count_passes() {
        PASSES.set(PASSES.get() + 1);
    }

    /// Only places that tie for the start need their directions: a path of 1000 anchors restarted at
    /// one of them, or on a side, looks at a few places and not at each anchor and side.
    #[test]
    fn directions_are_found_only_for_places_that_tie() {
        let points: Vec<Point> = (0..1000).map(|i| (Vec2::from_angle(f64::from(i) * TAU / 1000.0) * 500.0).to_point()).collect();
        let orig = SubPath::polyline(&points, true);
        for start in [points[500], points[500].midpoint(points[501])] {
            PASSES.set(0);
            let got = start_nearest(orig.clone(), start, &orig);
            let passes = PASSES.get();
            assert!(got.anchors[0].p.distance(start) < 1e-9);
            assert!(passes <= 8, "directions of {passes} places found");
        }
    }

    pub(super) fn count_matches(n: usize) {
        MATCHES.set(MATCHES.get() + n);
    }

    /// A square drawn 500 times over and restarted at its corner compares each way through the
    /// corner once, not each of its 500 anchors there with all the others.
    #[test]
    fn a_path_that_repeats_itself_is_matched_once() {
        let square = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let points: Vec<Point> = std::iter::repeat_n(square, 500).flatten().map(|(x, y)| Point::new(x, y)).collect();
        let orig = SubPath::polyline(&points, true);
        MATCHES.set(0);
        let got = start_nearest(orig.clone(), Point::new(10.0, 10.0), &orig);
        assert_eq!(got.anchors[0].p, Point::new(10.0, 10.0));
        assert!(MATCHES.get() <= 8, "{} places compared", MATCHES.get());
    }

    /// A refit rotated to another petal finds the first petal with only a few comparisons per visit.
    #[test]
    fn a_rosette_matches_only_nearby_directions_at_its_center() {
        /// The number of distinct visits to the center.
        const PETALS: u32 = 500;
        let tips = |i| {
            let angle = f64::from(i) * TAU / f64::from(PETALS);
            [(Vec2::from_angle(angle) * 100.0).to_point(), (Vec2::from_angle(angle + 0.004) * 100.0).to_point()]
        };
        let orig: Vec<_> = (0..PETALS)
            .flat_map(|i| {
                let [out, back] = tips(i);
                [Point::ZERO, Point::ZERO.lerp(out, 0.5), out, back]
            })
            .collect();
        let orig = SubPath::polyline(&orig, true);
        let fit: Vec<_> = (1..=PETALS)
            .flat_map(|i| {
                let [out, back] = tips(i % PETALS);
                [Point::ZERO, out, back]
            })
            .collect();
        let fit = SubPath::polyline(&fit, true);
        MATCHES.set(0);
        let got = start_nearest(fit, Point::ZERO, &orig);
        assert_eq!([got.anchors[0].p, got.anchors[1].p, got.anchors[2].p], [Point::ZERO, tips(0)[0], tips(0)[1]]);
        let compared = MATCHES.get();
        assert!((PETALS as usize..=4 * PETALS as usize).contains(&compared), "{compared} places compared");
    }

    /// Visits that all leave a point in one direction and reach it from different ones are told apart
    /// with a few comparisons each, and so are those that all reach it from one direction.
    #[test]
    fn visits_that_share_a_direction_are_matched_with_a_few_comparisons_each() {
        const VISITS: usize = 500;
        let fan = |i: usize| Point::new(100.0, 10.0 + i as f64 / VISITS as f64);
        let shared = Point::new(100.0, 0.0);
        for leaves_alike in [true, false] {
            let points: Vec<Point> =
                (0..VISITS).flat_map(|i| if leaves_alike { [Point::ZERO, shared, fan(i)] } else { [Point::ZERO, fan(i), shared] }).collect();
            let orig = SubPath::polyline(&points, true);
            let mut sp = orig.clone();
            sp.anchors.rotate_left(3);
            MATCHES.set(0);
            let got = start_nearest(sp, Point::ZERO, &orig);
            assert_eq!([got.anchors[1].p, got.anchors[2].p], [points[1], points[2]]);
            let compared = MATCHES.get();
            assert!((VISITS..=8 * VISITS).contains(&compared), "{compared} places compared");
        }
    }

    /// Two ways that cross at a very small angle are told apart.
    #[test]
    fn a_path_restarted_at_a_shallow_crossing_starts_on_its_first_pass() {
        for rise in [0.05, 0.002] {
            let points = [(-100.0, 0.0), (0.0, 0.0), (100.0, 0.0), (100.0, 10.0), (-100.0, -rise), (0.0, 0.0), (100.0, rise), (100.0, -10.0)];
            let orig = SubPath::polyline(&points.map(|(x, y)| Point::new(x, y)), true);
            for turn in 0..points.len() {
                let mut sp = orig.clone();
                sp.anchors.rotate_left(turn);
                let got = start_nearest(sp, Point::ZERO, &orig);
                assert_eq!([got.anchors[0].p, got.anchors[1].p], [Point::ZERO, Point::new(100.0, 0.0)], "rise {rise}, turned by {turn}");
            }
        }
    }

    /// The search by halves agrees with the path-order scan for repeated directions and near ties.
    #[test]
    fn place_lookup_matches_a_plain_scan() {
        let mut seed = 0x18af_7e09_4f67_cd21;
        for n in 0..64 {
            let mut random = || rnd(&mut seed);
            let base = [random() * TAU / 2.0, if n % 2 == 0 { TAU / 2.0 } else { random() * TAU / 2.0 }];
            let places: Vec<_> = (0..n)
                .map(|i| {
                    let pass = match i % 4 {
                        0 => base.map(Vec2::from_angle),
                        1 => base.map(|a| Vec2::from_angle(a + random() * 0.002)),
                        // As far apart as rounding makes them.
                        2 => base.map(|a| Vec2::from_angle(a + random() * 1e-7)),
                        _ => [Vec2::from_angle(random() * TAU / 2.0), Vec2::from_angle(random() * TAU / 2.0)],
                    };
                    KnownPlace { distance: (1.0 + random()) * 2.0 * START_LEVEL, at: (i, 0.5), pass }
                })
                .collect();
            let queries = [base, base.map(|a| a + 0.001), base.map(|a| a + 0.01), [0.0, TAU / 2.0], [0.0, -TAU / 2.0]];
            let expected = queries.map(|query| {
                let query = query.map(Vec2::from_angle);
                let apart = |p: &KnownPlace| pass_distance(&p.pass, &query);
                let best = places.iter().map(apart).fold(f64::INFINITY, f64::min);
                let aligned = || places.iter().filter(|p| apart(p) <= best + ALIKE);
                let nearest = aligned().map(|p| p.distance).fold(f64::INFINITY, f64::min);
                aligned().find(|p| p.distance <= nearest + START_LEVEL).map_or((usize::MAX, f64::INFINITY), |p| p.at)
            });
            let places = Places::new(places);
            for (query, expected) in queries.into_iter().zip(expected) {
                assert_eq!(place_of(&places, &query.map(Vec2::from_angle)), expected, "{n} places at {query:?}");
            }
        }
    }

    /// Two ways in one direction that run closer together than [`START_TIE`] keep their own places:
    /// between them the path starts on the first, whichever comes first in the refit.
    #[test]
    fn ways_in_one_direction_close_together_keep_their_places() {
        for y in [0.8, 1.0 / 32.0, 1.0 / 256.0].map(|part| part * START_TIE) {
            let points =
                [(-50.0, 0.0), (0.0, 0.0), (50.0, 0.0), (50.0, 40.0), (-50.0, 40.0), (-50.0, y), (0.0, y), (50.0, y), (60.0, -40.0), (-60.0, -40.0)];
            let orig = SubPath::polyline(&points.map(|(x, y)| Point::new(x, y)), true);
            for turn in 0..points.len() {
                let mut sp = orig.clone();
                sp.anchors.rotate_left(turn);
                let got = start_nearest(sp, Point::new(0.0, y / 2.0), &orig);
                assert_eq!(got.anchors[0].p, Point::new(0.0, 0.0), "{y} apart, turned by {turn}");
            }
        }
    }

    /// A closed polygon of `n` anchors and `n` points equally far from its centre: tied candidates, each placed along
    /// the polygon by a search of its segments, in order, so the first stays unless a later one comes earlier.
    #[test]
    fn placing_tied_points_stops_at_its_work_limit() {
        let n = 400usize;
        let ring: Vec<Point> = (0..n)
            .map(|i| {
                let angle = i as f64 * std::f64::consts::TAU / n as f64;
                Point::new(100.0 * angle.cos(), 100.0 * angle.sin())
            })
            .collect();
        let orig = SubPath::polyline(&ring, true);
        // The candidates in reverse: with no limit the earliest along the ring wins.
        let candidates = || ring.iter().enumerate().rev().map(|(i, p)| (1.0, *p, i));
        let pass = |&i: &usize| pass_at(&orig, (i, 0.0));
        assert_eq!(earliest_nearest_within(candidates(), pass, &orig, usize::MAX), Some(0));
        PLACES.set(0);
        let capped = earliest_nearest_within(candidates(), pass, &orig, 10 * n);
        let searched = PLACES.get();
        assert!(searched <= 10, "{searched} points placed under a limit of ten");
        assert!(capped.is_some(), "a tie past the limit keeps the point it has");
    }

    pub(super) fn count_places() {
        PLACES.set(PLACES.get() + 1);
    }

    /// A refitted run across the start of a closed path that crosses itself at its start keeps the
    /// start on the run: the unselected segment through the old start is not split.
    #[test]
    fn a_run_across_the_start_keeps_the_start_on_the_run() {
        let pts = [
            (0.0, 0.0),
            (10.0, 0.3),
            (20.0, -0.3),
            (30.0, 0.3),
            (40.0, 0.6),
            (40.0, 50.0),
            (0.0, 50.0),
            (0.0, -50.0),
            (-40.0, -50.0),
            (-40.0, 0.6),
            (-30.0, 0.3),
            (-20.0, -0.3),
            (-10.0, 0.3),
        ];
        let sp = SubPath::new(pts.iter().map(|&(x, y)| Anchor::corner(Point::new(x, y))).collect(), true);
        let path = PathData::new(vec![sp]);
        let picked: BTreeSet<(usize, usize)> = [9, 10, 11, 12, 0, 1, 2, 3].into_iter().map(|s| (0, s)).collect();
        let out = simplify_part(&path, &picked, &SimplifyOptions { tolerance: 1.0, ..SimplifyOptions::default() });
        let got = &out.path.subpaths[0];
        let n = got.anchors.len();
        assert!(n < pts.len(), "{n} anchors");
        let (top, bottom) = (Point::new(0.0, 50.0), Point::new(0.0, -50.0));
        assert!(
            (0..n).any(|i| got.anchors[i].p == top && got.anchors[(i + 1) % n].p == bottom),
            "the segment through the old start was split: {:?}",
            got.anchors.iter().map(|a| a.p).collect::<Vec<_>>()
        );
        assert!(got.anchors[0].p.x.abs() < 40.0 && got.anchors[0].p.y.abs() <= 1.0, "start {:?}", got.anchors[0].p);
    }

    /// A closed polyline from its start at (0, 0) up to (0, 10) whose diagonal from (-20, -20) to
    /// (20, 20) crosses it at that start, with two anchors on the diagonal that a refit drops.
    fn crossing_at_start() -> SubPath {
        let pts = [(0, 0), (0, 10), (40, 10), (40, -20), (-20, -20), (-10, -10), (10, 10), (20, 20), (20, 30), (-10, 30), (-10, 0)];
        SubPath::polyline(&pts.map(|(x, y)| Point::new(f64::from(x), f64::from(y))), true)
    }

    /// A refitted run that keeps an anchor at the old start of a closed path starts the path at that
    /// anchor, though a segment of the run that crosses the path there comes first in the run.
    #[test]
    fn a_run_that_keeps_the_start_anchor_starts_there() {
        let path = PathData::new(vec![crossing_at_start()]);
        let picked: BTreeSet<(usize, usize)> = [0, 4, 5, 6, 7, 8, 9, 10].into_iter().map(|s| (0, s)).collect();
        let opts = SimplifyOptions { tolerance: 0.01, corner_angle_deg: 1.0, straight_lines: true, ..SimplifyOptions::default() };
        let got = &simplify_part(&path, &picked, &opts).path.subpaths[0];
        let ps: Vec<Point> = got.anchors.iter().map(|a| a.p).collect();
        assert_eq!(ps.len(), 9, "{ps:?}");
        assert_eq!((ps[0], ps[1]), (Point::new(0.0, 0.0), Point::new(0.0, 10.0)), "{ps:?}");
        assert_eq!(ps.iter().filter(|&&p| p == Point::ZERO).count(), 1, "{ps:?}");
    }

    /// The whole closed path refitted keeps its start anchor first when a segment of the refit
    /// crosses the path there.
    #[test]
    fn a_refit_that_keeps_the_start_anchor_starts_there() {
        let sp = crossing_at_start();
        let mut fit = sp.clone();
        fit.anchors.retain(|a| ![Point::new(-10.0, -10.0), Point::new(10.0, 10.0)].contains(&a.p));
        fit.anchors.rotate_left(4);
        let n = fit.anchors.len();
        let (got, cut, _) = keep_start(fit, &sp, 0..n);
        let ps: Vec<Point> = got.anchors.iter().map(|a| a.p).collect();
        assert_eq!(cut, None, "{ps:?}");
        assert_eq!((ps[0], ps[1]), (Point::new(0.0, 0.0), Point::new(0.0, 10.0)), "{ps:?}");
    }

    /// Candidates tied at one point are placed along the old path once, not once each, and the first
    /// given still wins the tie.
    #[test]
    fn tied_candidates_at_one_point_are_placed_once() {
        let orig = SubPath::new(
            vec![Anchor::corner(Point::new(0.0, 0.0)), Anchor::corner(Point::new(100.0, 0.0)), Anchor::corner(Point::new(100.0, 100.0))],
            true,
        );
        // Each passes the point in a direction of its own.
        let pass = |i: i32| [Vec2::from_angle(f64::from(i) * 1e-6); 2];
        let candidates = (0..1000).map(|i| (0.0, Point::new(0.0, 0.0), i));
        PLACES.set(0);
        let got = earliest_nearest(candidates, |&i| pass(i), &orig);
        let places = PLACES.get();
        assert_eq!(got, Some(0));
        assert_eq!(places, 1, "searches of the old path for 1000 candidates at one point");
    }

    /// A mirrored loop has both of its visits at its crossing, where the distance along the curve also
    /// has a critical point at the middle of the loop.
    #[test]
    fn a_mirrored_loop_has_both_visits_at_its_crossing() {
        // Half the distance between the ends, and the place of the first handle.
        for (a, b, h) in [(10.0, 60.0, 20.0), (20.0, 50.0, 20.0), (20.0, 70.0, 30.0), (20.0, 80.0, 10.0), (30.0, 90.0, 10.0)] {
            let c = CubicBez::new((-a, 0.0), (b, h), (-b, h), (a, 0.0));
            let (s, u) = loop_ends(&c).unwrap();
            for t in [s, u] {
                let hits: Vec<_> = visits(c, c.eval(t)).map(|(_, t)| t).collect();
                assert_eq!(hits.len(), 2, "{a} {b} {h} at {t}: {hits:?}");
                assert!((hits[0] - s).abs() < 1e-9 && (hits[1] - u).abs() < 1e-9, "{a} {b} {h} at {t}: {hits:?}");
            }
        }
    }

    /// A closed path with a mirrored loop restarted at the loop's crossing starts on the first branch.
    #[test]
    fn a_mirrored_loop_starts_on_its_first_branch_at_its_crossing() {
        for (a, b, h) in [(10.0, 60.0, 30.0), (20.0, 120.0, 30.0), (60.0, 110.0, 30.0), (70.0, 120.0, 40.0)] {
            let c = CubicBez::new((-a, 0.0), (b, h), (-b, h), (a, 0.0));
            let (s, _) = loop_ends(&c).unwrap();
            let start = Point::new(0.0, c.eval(s).y);
            let anchors = [Anchor::with_handles(c.p0, c.p0, c.p1), Anchor::with_handles(c.p3, c.p2, c.p3), Anchor::corner(Point::new(0.0, -80.0))];
            let orig = SubPath::new(anchors.to_vec(), true);
            let got = start_nearest(orig.clone(), start, &orig);
            assert!(got.anchors[0].p.distance(start) < 1e-9, "{a} {b} {h}");
            let (leaves, first) = (start_tangent(&got.segment(0)), start_tangent(&c.subsegment(s..0.5)));
            assert!((leaves - first).hypot() < 1e-6, "{a} {b} {h}: on the second branch");
        }
    }

    /// A segment that loops over itself has two visits only where both branches are as near, and one
    /// at the middle of its loop.
    #[test]
    fn visits_are_ordered_and_skip_the_shared_split() {
        // With z = t - 0.5, x = z³ - z/16 and y = height * (z² - 1/16).
        let loop_with_height = |height: f64| {
            let (x0, x1) = (-3.0 / 32.0, 13.0 / 96.0);
            let (y0, y1) = (height * 3.0 / 16.0, -height * 7.0 / 48.0);
            CubicBez::new((x0, y0), (x1, y1), (-x1, y1), (-x0, y0))
        };
        let c = loop_with_height(1.0);
        let shallow = loop_with_height(0.00016);
        // With z = t - 1/8, x = 12 z³ - 147/1024 z and y = 393216 z²: beside its middle the loop is so
        // narrow that both branches are within the tolerance there.
        let narrow =
            CubicBez::new((-45.0 / 8192.0, 6144.0), (1099.0 / 8192.0, -26624.0), (-10045.0 / 8192.0, 71680.0), (64827.0 / 8192.0, 301_056.0));
        let cases: [(CubicBez, Point, &[f64]); 8] = [
            (narrow, narrow.eval(0.125 + 1.907e-6), &[0.125 - 1.87e-6, 0.125 + 1.907e-6]),
            (c, Point::ZERO, &[0.25, 0.75]),
            (c, c.eval(0.5), &[0.5]),
            (c, c.eval(0.5 - 1e-7), &[0.5 - 1e-7]),
            (c, c.eval(0.5 + 1e-7), &[0.5 + 1e-7]),
            (c, c.eval(0.875), &[0.875]),
            (c.subsegment(0.0..0.375), Point::ZERO, &[2.0 / 3.0]),
            (shallow, Point::new(-1e-8, -4.9999e-6), &[0.25, 0.75]),
        ];
        for (curve, point, expected) in cases {
            let hits: Vec<_> = visits(curve, point).map(|(_, t)| t).collect();
            assert_eq!(hits.len(), expected.len(), "{point:?}: {hits:?}");
            assert!(hits.iter().zip(expected).all(|(t, want)| (t - want).abs() < 1e-6), "{point:?}: {hits:?}");
        }
    }

    /// A segment that loops over itself passes its crossing twice: a path with that segment, whole or
    /// split at both visits, starts on the first of them.
    #[test]
    fn a_segment_that_crosses_itself_starts_on_its_first_visit() {
        // It is mirrored about x = 50, so it crosses itself where it passes x = 50 before its middle.
        let c = CubicBez::new((0.0, 0.0), (140.0, 90.0), (-40.0, 90.0), (100.0, 0.0));
        let (mut lo, mut hi) = (0.0, 0.4);
        assert!(c.eval(lo).x < 50.0 && c.eval(hi).x > 50.0);
        for _ in 0..60 {
            let mid = f64::midpoint(lo, hi);
            if c.eval(mid).x < 50.0 { lo = mid } else { hi = mid }
        }
        let crossing = c.eval(lo);
        assert!(crossing.distance(c.eval(1.0 - lo)) < 1e-9);
        let [a, b] = [Anchor::with_handles(c.p0, c.p0, c.p1), Anchor::with_handles(c.p3, c.p2, c.p3)];
        let orig = SubPath::new(vec![a, b, Anchor::corner(Point::new(50.0, -80.0))], true);
        let parts = [c.subsegment(0.0..lo), c.subsegment(lo..1.0 - lo), c.subsegment(1.0 - lo..1.0)];
        let split =
            [(a.p, a.h_in, parts[0].p1), (crossing, parts[0].p2, parts[1].p1), (crossing, parts[1].p2, parts[2].p1), (b.p, parts[2].p2, b.h_out)];
        let mut split: Vec<Anchor> = split.map(|(p, i, o)| Anchor::with_handles(p, i, o)).to_vec();
        split.push(orig.anchors[2]);
        let first = start_tangent(&parts[1]);
        for anchors in [orig.anchors.to_vec(), split] {
            for turn in 0..anchors.len() {
                let mut sp = SubPath::new(anchors.clone(), true);
                sp.anchors.rotate_left(turn);
                let n = sp.anchors.len();
                let got = start_nearest(sp, crossing, &orig);
                assert!(got.anchors[0].p.distance(crossing) < 1e-9);
                assert!(start_tangent(&got.segment(0)).dot(first) > 1.0 - 1e-6, "{n} anchors turned by {turn}");
            }
        }
    }

    /// Restarts a closed path at a point on the second branch of its first segment `c`, `off` points
    /// along from where `c` crosses itself, and checks that it starts on the first branch. `c` is
    /// mirrored about x = 0 and passes it upward in x before `before`, and again before its end.
    fn assert_starts_on_the_first_branch(c: CubicBez, before: f64, off: f64) {
        let (mut lo, mut hi) = (0.0, before);
        assert!(c.eval(lo).x < 0.0 && c.eval(hi).x > 0.0);
        for _ in 0..80 {
            let mid = f64::midpoint(lo, hi);
            if c.eval(mid).x < 0.0 { lo = mid } else { hi = mid }
        }
        let first = start_tangent(&c.subsegment(lo..0.5));
        let start = c.eval(1.0 - lo) + end_tangent(&c.subsegment(0.5..1.0 - lo)) * off;
        assert!(c.subsegment(0.0..0.5).nearest(start, 1e-15).distance_sq.sqrt() < START_TIE, "the first branch is as near");
        assert!(c.p0.distance(start) > START_SNAP && c.p3.distance(start) > START_SNAP, "no anchor is near");
        let anchors = [Anchor::with_handles(c.p0, c.p0, c.p1), Anchor::with_handles(c.p3, c.p2, c.p3), Anchor::corner(Point::new(0.0, -80.0))];
        let orig = SubPath::new(anchors.to_vec(), true);
        for turn in 0..3 {
            let mut sp = orig.clone();
            sp.anchors.rotate_left(turn);
            let got = start_nearest(sp, start, &orig);
            assert!(got.anchors[0].p.distance(start) < START_TIE, "turned by {turn}");
            assert!(start_tangent(&got.segment(0)).dot(first) > 0.9, "turned by {turn}: on the second branch");
        }
    }

    /// The branches of a loop smaller than [`START_TIE`] are still told apart by their directions,
    /// though the far side of the loop is as near as they are.
    #[test]
    fn a_tiny_loop_starts_on_its_first_branch() {
        // With z = t - 0.5 and r = 1/32, x is (z³ - r² z) / 64 and y is r (z² - r²) / 64.
        let r = 1.0_f64 / 32.0;
        let (x, dx) = ((r * r / 2.0 - 0.125) / 64.0, (0.75 - r * r) / 192.0);
        let (y, dy) = (r * (0.25 - r * r) / 64.0, -r / 192.0);
        let c = CubicBez::new((x, y), (x + dx, y + dy), (-x - dx, y + dy), (-x, y));
        assert_starts_on_the_first_branch(c, 0.5 - r / 2.0, 9e-8);
    }

    /// Where a segment crosses itself at a small angle, its first branch is as near as the second one
    /// also at a point hundreds of times farther from the crossing than that.
    #[test]
    fn a_shallow_self_crossing_starts_on_its_first_branch_beside_it() {
        assert_starts_on_the_first_branch(CubicBez::new((-50.0, 0.0), (90.0, 1e5), (-90.0, 1e5), (50.0, 0.0)), 0.4, 4e-4);
    }

    /// A long segment can cross itself within a millionth of its parameter from its ends and still
    /// some way from its anchors.
    #[test]
    fn a_self_crossing_beside_the_ends_of_a_long_segment_starts_on_its_first_branch() {
        assert_starts_on_the_first_branch(CubicBez::new((-0.1, 0.0), (1e5, 1e5), (-1e5, 1e5), (0.1, 0.0)), 1e-3, 2e-7);
    }

    /// An anchor drawn twice at a crossing has a segment with no direction between its copies. The way
    /// through the crossing there is still told from the other one when the refit drops the copy.
    #[test]
    fn a_doubled_anchor_at_a_crossing_keeps_its_direction() {
        let at = |x: f64, y: f64| Anchor::corner(Point::new(x, y));
        // North through the crossing first, and northeast later.
        let north = [at(0.0, -50.0), at(0.0, 0.0)];
        let rest = [at(0.0, 50.0), at(-90.0, 50.0), at(-50.0, -50.0), at(0.0, 0.0), at(50.0, 50.0), at(90.0, -50.0)];
        let orig = SubPath::new([&north[..], &[at(0.0, 0.0)], &rest[..]].concat(), true);
        let fit = [&north[..], &rest[..]].concat();
        for turn in 0..fit.len() {
            let mut sp = SubPath::new(fit.clone(), true);
            sp.anchors.rotate_left(turn);
            let got = start_nearest(sp, Point::ZERO, &orig);
            assert_eq!([got.anchors[0].p, got.anchors[1].p], [Point::ZERO, Point::new(0.0, 50.0)], "turned by {turn}");
        }
    }

    /// A revisited point whose places were dropped is searched again, with the same result.
    #[test]
    fn revisiting_an_evicted_point_searches_the_path_again() {
        let (a, b) = (Point::ZERO, Point::new(100.0, 0.0));
        let visits = 600;
        // Each visit leaves in a different direction. Either point fits in the cache on its own.
        let points: Vec<_> = (0..visits)
            .flat_map(|i| {
                let offset = Vec2::new(10.0, 10.0 + i as f64 / 50.0);
                [a, a + offset, b, b + offset]
            })
            .collect();
        let orig = SubPath::polyline(&points, true);
        let candidate = |point, segment| (0.0, point, segment);
        let pass = |&segment: &usize| pass_at(&orig, (segment, 0.0));
        let last = 4 * (visits - 1);
        let [first_a, first_b, last_a, last_b] = [candidate(a, 0), candidate(b, 2), candidate(a, last), candidate(b, last + 2)];

        PLACES.set(0);
        let grouped = earliest_nearest([last_a, first_a, last_b, first_b], pass, &orig);
        assert_eq!(PLACES.get(), 2);
        assert_eq!(grouped, Some(0));

        PLACES.set(0);
        let interleaved = earliest_nearest([last_a, last_b, first_a, first_b], pass, &orig);
        assert_eq!(PLACES.get(), 4);
        assert_eq!(interleaved, grouped);
    }

    /// Figure eights of four cubics, at three sizes, restarted at the point where they cross
    /// themselves: whichever anchor the path came with first, it starts on the way through the
    /// crossing that comes first along the path as it was.
    #[test]
    fn a_path_restarted_where_it_crosses_itself_starts_on_its_first_pass() {
        let mut seed = 0x2545_f491_4f6c_dd1d;
        let mut crossed = 0;
        for k in 0..150 {
            let size = [1.0, 100.0, 10_000.0][k % 3];
            // The first and the third side cross: they run between opposite corners of a square.
            let mut away = || Vec2::new(rnd(&mut seed), rnd(&mut seed)) * 0.1;
            let corners = [Point::new(0.0, 0.0), Point::new(1.0, 1.0), Point::new(1.0, 0.0), Point::new(0.0, 1.0)].map(|p| p + away());
            let runs = [Vec2::new(0.3, 0.3), Vec2::new(0.3, 0.3), Vec2::new(-0.3, 0.3), Vec2::new(-0.3, 0.3)].map(|v| v + away());
            let scaled = |p: Point| (p.to_vec2() * size).to_point();
            let anchors = corners.iter().zip(runs).map(|(&p, v)| Anchor::with_handles(scaled(p), scaled(p - v), scaled(p + v)));
            let orig = SubPath::new(anchors.collect(), true);
            let (first, third) = (orig.segment(0), orig.segment(2));
            // Their crossing by bisection: how far the third side is to the left of the first one there.
            let side = |t: f64| {
                let p = third.eval(t);
                let on = first.nearest(p, 1e-12).t;
                (first.eval(on + 1e-6) - first.eval(on - 1e-6)).cross(p - first.eval(on))
            };
            let (mut lo, mut hi) = (0.0, 1.0);
            assert!(side(lo) * side(hi) < 0.0, "drawing {k} crosses itself");
            for _ in 0..60 {
                let mid = f64::midpoint(lo, hi);
                if side(lo) * side(mid) <= 0.0 { hi = mid } else { lo = mid }
            }
            let crossing = third.eval(lo);
            let [along, other] = [first, third].map(|c| {
                let t = c.nearest(crossing, 1e-12).t;
                unit(c.eval(t + 1e-6) - c.eval(t - 1e-6)).unwrap()
            });
            for turn in 0..4 {
                let mut sp = orig.clone();
                sp.anchors.rotate_left(turn);
                let got = start_nearest(sp, crossing, &orig);
                assert!(got.anchors[0].p.distance(crossing) < 1e-6 * size.max(1.0));
                let leaves = start_tangent(&got.segment(0));
                assert!(leaves.dot(along) > leaves.dot(other), "drawing {k} turned by {turn}");
                crossed += 1;
            }
        }
        assert_eq!(crossed, 600);
    }

    /// Where a path has an anchor on both of its ways through one point, it starts at the one that
    /// comes first along the path as it was.
    #[test]
    fn a_path_restarted_at_two_anchors_at_one_point_starts_at_the_first() {
        let points = [(0.0, 0.0), (50.0, 50.0), (100.0, 100.0), (100.0, 0.0), (50.0, 50.0), (0.0, 100.0)];
        let orig = SubPath::polyline(&points.map(|(x, y)| Point::new(x, y)), true);
        for turn in 0..6 {
            let mut sp = orig.clone();
            sp.anchors.rotate_left(turn);
            let got = start_nearest(sp, Point::new(50.0, 50.0), &orig);
            assert_eq!(
                (got.anchors.len(), got.anchors[0].p, got.anchors[1].p),
                (6, Point::new(50.0, 50.0), Point::new(100.0, 100.0)),
                "turned by {turn}"
            );
        }
    }

    /// The next number from `seed`, from -1 to 1.
    fn rnd(seed: &mut u64) -> f64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed % 2001) as f64 / 1000.0 - 1.0
    }

    /// A subpath of `n` anchors from `seed`: corners, smooth points and points with one handle.
    fn random_subpath(seed: &mut u64, n: usize, closed: bool) -> SubPath {
        let mut rnd = || {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            *seed
        };
        let anchors = (0..n)
            .map(|i| {
                let p = Point::new(i as f64 * 20.0 + (rnd() % 100) as f64 / 10.0, (rnd() % 400) as f64 / 4.0);
                let off = Vec2::new((rnd() % 300) as f64 / 10.0 - 15.0, (rnd() % 300) as f64 / 10.0 - 15.0);
                match rnd() % 4 {
                    0 => Anchor::corner(p),
                    1 => Anchor::smooth(p, p + off),
                    2 => Anchor::with_handles(p, p, p + off),
                    _ => Anchor::with_handles(p, p - off, p),
                }
            })
            .collect();
        SubPath::new(anchors, closed)
    }

    /// `sp` with [`remove_anchor`] run for each of `indexes`, the last first.
    fn one_at_a_time(sp: &SubPath, indexes: &[usize]) -> SubPath {
        let mut order = indexes.to_vec();
        order.sort_unstable_by(|a, b| b.cmp(a));
        order.dedup();
        let mut out = sp.clone();
        for i in order {
            remove_anchor(&mut out, i);
        }
        out
    }

    fn assert_same_bits(got: &SubPath, want: &SubPath, what: &str) {
        let bits = |sp: &SubPath| -> Vec<[u64; 6]> {
            sp.anchors.iter().map(|a| [a.p.x, a.p.y, a.h_in.x, a.h_in.y, a.h_out.x, a.h_out.y].map(f64::to_bits)).collect()
        };
        assert_eq!(got.closed, want.closed, "closed: {what}");
        assert_eq!(bits(got), bits(want), "{what}");
        assert_eq!(got.anchors.iter().map(|a| a.kind).collect::<Vec<_>>(), want.anchors.iter().map(|a| a.kind).collect::<Vec<_>>(), "{what}");
    }

    #[test]
    fn removing_anchors_together_gives_what_removing_them_one_at_a_time_gives() {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        for case in 0..600 {
            let n = case % 40 + 1;
            let closed = case % 2 == 0;
            let sp = random_subpath(&mut seed, n, closed);
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            // Up to n + 2 picks over 0..n + 2: runs of neighbors, both ends, everything, repeats
            // and indexes past the end.
            let picks = (seed % (n as u64 + 3)) as usize;
            let mut indexes: Vec<usize> = (0..picks).map(|k| ((seed >> (k % 48)) as usize).wrapping_add(k * 7) % (n + 2)).collect();
            if case % 5 == 0 {
                indexes = (0..n).collect();
            }
            let mut got = sp.clone();
            let removed = remove_anchors(&mut got, &indexes);
            let want = one_at_a_time(&sp, &indexes);
            let what = format!("case {case}: {n} anchors, closed {closed}, removing {indexes:?}");
            assert_same_bits(&got, &want, &what);
            assert_eq!(removed, sp.anchors.len() - want.anchors.len(), "{what}");
        }
    }

    #[test]
    fn removing_anchors_together_keeps_each_step_of_one_at_a_time() {
        let curve = |p: Point, d: f64| Anchor::smooth(p, p + Vec2::new(d, 25.0));
        let pts = [Point::new(0.0, 0.0), Point::new(50.0, 40.0), Point::new(100.0, 0.0), Point::new(150.0, 40.0), Point::new(200.0, 0.0)];
        let cases: Vec<(SubPath, Vec<usize>)> = vec![
            // A refit at one removal makes the next segment curved, which the next removal refits.
            (
                SubPath::new(
                    vec![Anchor::corner(pts[0]), Anchor::corner(pts[1]), curve(pts[2], 20.0), Anchor::corner(pts[3]), Anchor::corner(pts[4])],
                    false,
                ),
                vec![1, 2, 3],
            ),
            // The last anchor of an open path goes, then the one before it becomes the end.
            (SubPath::new(pts.iter().map(|&p| curve(p, 15.0)).collect(), false), vec![2, 3, 4]),
            // The first anchor of a closed path refits across the wrap.
            (SubPath::new(pts.iter().map(|&p| curve(p, -10.0)).collect(), true), vec![0, 4]),
            // A closed path down to two anchors stays closed with a handle, and opens without one.
            (SubPath::new(pts.iter().map(|&p| curve(p, 10.0)).collect(), true), vec![1, 2, 3]),
            (SubPath::polyline(&pts, true), vec![1, 2, 3]),
            (SubPath::polyline(&pts, true), vec![0, 1, 2, 3]),
            (SubPath::polyline(&pts[..1], false), vec![0]),
            (SubPath::new(vec![], true), vec![0]),
        ];
        for (sp, indexes) in cases {
            let mut got = sp.clone();
            remove_anchors(&mut got, &indexes);
            assert_same_bits(&got, &one_at_a_time(&sp, &indexes), &format!("{sp:?} removing {indexes:?}"));
        }
    }

    #[test]
    fn removing_anchors_together_moves_each_anchor_left_at_most_once() {
        let n = 2001;
        let pts: Vec<Point> = (0..n).map(|i| Point::new(i as f64, (i % 2) as f64)).collect();
        let mut sp = SubPath::polyline(&pts, false);
        let every_other: Vec<usize> = (1..n).step_by(2).collect();
        MOVES.set(0);
        assert_eq!(remove_anchors(&mut sp, &every_other), n / 2);
        assert_eq!(sp.anchors.len(), n - n / 2);
        let moves = MOVES.get();
        assert!(moves < n, "{moves} anchors moved to remove {} of {n}", n / 2);
    }

    /// The samples of a subpath with no corner and the point-based smoothing spread used to check
    /// [`smooth_points`].
    fn smooth_samples(sp: &SubPath, level: f64) -> (Vec<Point>, f64) {
        let path = PathData::single(sp.clone());
        let opts = smooth_options(&path, level);
        let mut pts = Vec::new();
        for (k, s) in subpath_segs(sp).iter().enumerate() {
            sample(&s.c, sample_steps(&s.c, opts.tolerance), &mut pts, k == 0);
        }
        (pts, opts.smooth)
    }

    /// A traced outline: `n` straight segments around a circle of radius 200, each anchor moved in
    /// or out by up to 0.5 pt.
    fn traced_circle(n: usize) -> SubPath {
        let pts: Vec<Point> = (0..n)
            .map(|i| {
                let a = i as f64 / n as f64 * std::f64::consts::TAU;
                let r = 200.0 + 0.5 * ((i * 7919) % 13) as f64 / 13.0;
                Point::new(300.0 + r * a.cos(), 300.0 + r * a.sin())
            })
            .collect();
        SubPath::polyline(&pts, true)
    }

    /// [`smooth_points`] weighing every sample on its own.
    fn smooth_points_one_by_one(pts: &[Point], sigma: f64) -> Vec<Point> {
        let mut s = vec![0.0];
        for w in pts.windows(2) {
            s.push(s.last().copied().unwrap_or(0.0) + w[0].distance(w[1]));
        }
        let total = s.last().copied().unwrap_or(0.0);
        pts.iter()
            .zip(&s)
            .map(|(&p, &si)| {
                let reach = (3.0 * sigma).min(si).min(total - si);
                if reach <= 1e-9 {
                    return p;
                }
                let spread = reach / 3.0;
                let (mut sum, mut weight) = (Vec2::ZERO, 0.0);
                for (q, &sj) in pts.iter().zip(&s).filter(|(_, sj)| (*sj - si).abs() <= reach) {
                    let w = (-(sj - si) * (sj - si) / (2.0 * spread * spread)).exp();
                    sum += (*q - p) * w;
                    weight += w;
                }
                p + sum / weight
            })
            .collect()
    }

    /// Next value in 0..1 of a small linear congruential generator.
    fn next(seed: &mut u64) -> f64 {
        *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (*seed >> 11) as f64 / (1u64 << 53) as f64
    }

    #[test]
    fn smoothing_work_per_sample_stays_bounded_on_dense_paths() {
        // Weighing every sample within three spreads took 360 steps per sample for 1,000 anchors and
        // 2,949 for 16,000: the work grew with the square of the anchor count.
        for n in [1_000usize, 16_000] {
            let (pts, sigma) = smooth_samples(&traced_circle(n), 100.0);
            let mut work = 0;
            smooth_points_counted(&pts, sigma, &mut work);
            assert!(work <= 400 * pts.len(), "{n} anchors: {work} steps for {} samples", pts.len());
        }
        // A curve sampled at a tiny tolerance and smoothed far beyond its length.
        let c = CubicBez::new((0.0, 0.0), (0.0, 100.0), (100.0, 100.0), (100.0, 0.0));
        let mut pts = Vec::new();
        sample(&c, sample_steps(&c, 0.00001), &mut pts, true);
        let mut work = 0;
        smooth_points_counted(&pts, 1000.0, &mut work);
        assert!(work <= 400 * pts.len(), "{work} steps for {} samples", pts.len());
    }

    /// A spike on a closed loop whose samples are ten times denser on one half than on the other is
    /// smoothed out wherever it is, including at the sample halfway through the list, which is only
    /// about a quarter of the way round by length.
    #[test]
    fn loop_smoothing_smooths_a_spike_on_unevenly_sampled_loops() {
        let c = Point::new(300.0, 300.0);
        let on = |a: f64, r: f64| c + r * Vec2::from_angle(a);
        let mut pts: Vec<Point> = (0..300).map(|i| on(f64::from(i) / 300.0 * std::f64::consts::PI, 100.0)).collect();
        pts.extend((0..30).map(|i| on(std::f64::consts::PI * (1.0 + f64::from(i) / 30.0), 100.0)));
        let m = pts.len();
        pts.push(pts[0]);
        for spike in [m / 2, 0, 100] {
            let mut p = pts.clone();
            p[spike] = on(std::f64::consts::PI * spike as f64 / 300.0, 105.0);
            if spike == 0 {
                p[m] = p[0];
            }
            let out = smooth_loop_points(&p, 10.0);
            assert_eq!(out.len(), p.len());
            assert_eq!(out[0], out[m], "spike at {spike}: the loop stays closed");
            let left = out[spike].distance(c) - 100.0;
            assert!(left < 1.0, "spike at {spike}: {left} pt of 5 pt left");
        }
    }

    #[test]
    fn the_samples_of_a_flat_loop_and_its_line_segments_stay_within_the_result_limit() {
        for (curved, kept) in [(1, 0), (32, 1), (40, 1_000_000), (1_000, MAX_RUN_RESULT - 1_000), (3, MAX_RUN_RESULT - 7)] {
            let room = sample_room(curved, kept).unwrap_or_else(|| panic!("{curved} curved, {kept} kept: no room"));
            assert!((1..=MAX_SEGMENT_SAMPLES).contains(&room), "{curved} curved, {kept} kept: room {room}");
            assert!(curved * room + kept <= MAX_RUN_RESULT, "{curved} curved, {kept} kept: room {room}");
        }
        assert_eq!(sample_room(32, 0), Some(MAX_SEGMENT_SAMPLES));
        assert_eq!(sample_room(2, MAX_RUN_RESULT - 1), None);
        assert_eq!(sample_room(1, MAX_RUN_RESULT + 5), None);
    }

    #[test]
    fn lines_with_too_little_room_for_the_tolerance_are_not_used() {
        let c = CubicBez::new((0.0, 0.0), (0.0, 100.0), (100.0, 100.0), (100.0, 0.0));
        let tol = 0.01;
        let need = line_steps(&c, tol);
        assert!(need > 4, "{need}");
        assert_eq!(steps_within(&c, tol, need - 1), None);
        for room in [need, need + 3, MAX_SEGMENT_SAMPLES] {
            let steps = steps_within(&c, tol, room).unwrap_or_else(|| panic!("room {room}: no steps"));
            assert!((need..=room).contains(&steps), "room {room}: {steps} steps");
            let mut pts = Vec::new();
            sample(&c, steps, &mut pts, true);
            let lines: Vec<Line> = pts.windows(2).map(|p| Line::new(p[0], p[1])).collect();
            for i in 0..=1000 {
                let p = c.eval(f64::from(i) / 1000.0);
                let gap = lines.iter().map(|l| l.nearest(p, 1e-9).distance_sq.sqrt()).fold(f64::INFINITY, f64::min);
                assert!(gap <= tol + 1e-9, "room {room}, {steps} steps: {gap} at {i}");
            }
        }
    }

    #[test]
    fn smoothing_points_whose_arc_length_overflows_returns_every_point() {
        let pts: Vec<Point> = (0..40).map(|i| Point::new(if i % 2 == 0 { -1e308 } else { 1e308 }, f64::from(i))).collect();
        assert_eq!(smooth_points(&pts, 10.0).len(), pts.len());
    }

    #[test]
    fn grouped_smoothing_stays_within_a_thousandth_of_a_spread_of_weighing_one_by_one() {
        let mut seed = 7u64;
        for case in 0..300 {
            let n = 3 + (next(&mut seed) * 2000.0) as usize;
            let mut p = Point::ZERO;
            let mut dir: f64 = 0.0;
            let dense = next(&mut seed) < 0.5;
            let pts: Vec<Point> = (0..n)
                .map(|_| {
                    dir += (next(&mut seed) - 0.5) * 1.5;
                    let step = if dense { next(&mut seed) * 0.05 } else { next(&mut seed) * 5.0 };
                    p += Vec2::new(dir.cos(), dir.sin()) * step;
                    p
                })
                .collect();
            let sigma = 0.01 + next(&mut seed) * 50.0;
            let exact = smooth_points_one_by_one(&pts, sigma);
            let grouped = smooth_points(&pts, sigma);
            assert_eq!(grouped.len(), exact.len());
            for (i, (a, b)) in exact.iter().zip(&grouped).enumerate() {
                assert!(a.distance(*b) <= 1e-3 * sigma, "case {case}, point {i}: {a:?} and {b:?}, spread {sigma}");
            }
            assert_eq!((grouped.first(), grouped.last()), (pts.first(), pts.last()), "case {case}");
        }
    }
}
