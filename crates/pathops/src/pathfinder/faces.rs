//! The faces of an arrangement, found once for every merge [`FaceMerger`](super::FaceMerger) makes
//! of them.

use std::hash::{Hash as _, Hasher as _};
use std::ops::Range;

use super::*;
use crate::boolean::{eps_within, reach_of};

/// The faces of an arrangement by the inputs that cover them.
pub(super) struct Faces {
    /// The coverages that occur in the arrangement.
    covers: CoverIds,
    /// The faces, those of one coverage after those of another.
    faces: Vec<Face>,
    /// Where the faces of each coverage are in `faces`.
    of_cover: Vec<Range<usize>>,
    /// The coverages with a face that is a sliver.
    thin: Vec<Thin>,
    /// The sides of the edges at the slivers' corners.
    rims: Vec<Rim>,
    /// How the faces' contours share their edges, when [`Seams::new`] can tell.
    seams: Option<Seams>,
}

struct Face {
    /// Its outer contour and holes, as the contour pass gives them.
    path: BezPath,
    bounds: kurbo::Rect,
    /// Whether [`regions`] drops it as a sliver.
    sliver: bool,
}

/// A coverage with a sliver among its faces.
struct Thin {
    cover: usize,
    /// The coverages on the other side of the edges of its faces, each once, with the place of the
    /// first such edge in the order of the arrangement's edges.
    beside: Vec<(usize, usize)>,
}

/// One side of an edge that ends at a corner of a sliver.
struct Rim {
    /// The coverages on this side and on the other.
    cover: usize,
    other: usize,
    /// The edge's two ends ([`vertex_key`]).
    ends: [(u64, u64); 2],
}

/// The faces of an arrangement that a merge takes.
pub(super) struct Picked {
    /// Whether one of the merged regions has each coverage.
    covers: Vec<bool>,
    /// The faces, in the order the regions' coverages first come in.
    pub(super) faces: Vec<usize>,
    /// The inputs over the regions whose coverage no face of the arrangement has.
    apart: HashSet<usize>,
}

/// The faces merged on their own while the rest of input `shape` merges ([`FaceMerger::merge_rest`]).
pub(super) struct Rest<'a> {
    /// The input whose remainder is merged, by its place among the shapes.
    pub(super) shape: usize,
    /// The faces that merge on their own, which are not in the remainder.
    pub(super) merged: Vec<&'a Region>,
    /// The arrangement faces they match by coverage and inside point. Regions with no match are
    /// left out. `None` if a region has a source past the shapes or no inside point.
    pub(super) picked: Option<Picked>,
}

impl Faces {
    /// Gathers the contours of every face of `arr`, a contour pass for each batch of coverages, finds
    /// which are slivers and what lies beside them, and pairs up the edges that faces share.
    pub(super) fn new(arr: &Arrangement) -> Self {
        let (lists, sides) = coverages(arr);
        let mut by_cover: Vec<Vec<Face>> = lists.iter().map(|_| Vec::new()).collect();
        Self::gather(arr, lists.len(), &sides, |m, face| {
            if let Some(faces) = by_cover.get_mut(m) {
                faces.push(face);
            }
        });
        // A contour pass that fails gives no contours for any coverage in its batch: each of them
        // gets a pass of its own.
        for (m, faces) in by_cover.iter_mut().enumerate().filter(|(_, f)| f.is_empty()) {
            *faces = Self::of_one_cover(arr, &sides, m, lists.len());
        }
        let (mut faces, mut of_cover) = (Vec::new(), Vec::with_capacity(lists.len()));
        for found in by_cover {
            let start = faces.len();
            faces.extend(found);
            of_cover.push(start..faces.len());
        }
        let covers = CoverIds::new(lists);
        let thin = Self::thin(arr, &sides, &faces, &of_cover);
        let rims = Self::rims(arr, &sides, &faces);
        let seams = Seams::new(&faces, &arr.tidy);
        Self { covers, faces, of_cover, thin, rims, seams }
    }

    /// Calls `f` with each face that `sides` puts in one of the classes `0..classes`, and its class.
    fn gather(arr: &Arrangement, classes: usize, sides: &Sides, mut f: impl FnMut(usize, Face)) {
        each_classified_face(arr, classes, sides, |m, c, group| {
            #[cfg(test)]
            FACE_CONTOURS.with(|n| n.set(n.get() + 1));
            let mut path = BezPath::new();
            for &i in group {
                path.extend(c[i].path.iter());
            }
            let sliver = contours_to_path(c, group.iter().copied(), &arr.tidy).is_empty();
            f(m, Face { bounds: path.bounding_box(), path, sliver });
        });
    }

    /// The faces of coverage `cover`, one of the `covers` in `sides`, from a contour pass without the
    /// other coverages.
    fn of_one_cover(arr: &Arrangement, sides: &Sides, cover: usize, covers: usize) -> Vec<Face> {
        let classes: Vec<Option<usize>> = (0..covers).map(|m| (m == cover).then_some(0)).collect();
        let mut alone = sides.clone();
        renumber(arr, &mut alone, &classes);
        let mut found = Vec::new();
        Self::gather(arr, 1, &alone, |_, face| found.push(face));
        found
    }

    fn thin(arr: &Arrangement, sides: &Sides, faces: &[Face], of_cover: &[Range<usize>]) -> Vec<Thin> {
        let mut thin: Vec<Thin> = Vec::new();
        let mut place: HashMap<usize, usize> = HashMap::new();
        for (cover, range) in of_cover.iter().enumerate() {
            if faces.get(range.clone()).unwrap_or_default().iter().any(|f| f.sliver) {
                place.insert(cover, thin.len());
                thin.push(Thin { cover, beside: Vec::new() });
            }
        }
        if thin.is_empty() {
            return thin;
        }
        let mut met: HashSet<(usize, usize)> = HashSet::new();
        for (k, s) in arr.top.segment_indices().enumerate() {
            let (a, b) = (sides[s.first_half()], sides[s.second_half()]);
            for (turn, (cover, other)) in [(a, b), (b, a)].into_iter().enumerate() {
                if let (Some(cover), Some(other)) = (cover, other)
                    && let Some(t) = place.get(&cover).and_then(|&t| thin.get_mut(t))
                    && met.insert((cover, other))
                {
                    t.beside.push((2 * k + turn, other));
                }
            }
        }
        thin
    }

    /// The edges of `arr` that end at a corner of one of the slivers among `faces`.
    fn rims(arr: &Arrangement, sides: &Sides, faces: &[Face]) -> Vec<Rim> {
        let slivers = faces.iter().filter(|f| f.sliver);
        let corners: HashSet<(u64, u64)> = slivers.flat_map(|f| f.path.elements()).filter_map(|el| el.end_point()).map(vertex_key).collect();
        let mut rims = Vec::new();
        if corners.is_empty() {
            return rims;
        }
        for s in arr.top.segment_indices() {
            let (a, b) = (s.first_half(), s.second_half());
            let ends = [a, b].map(|e| vertex_key(arr.top.point(e).to_kurbo()));
            if ends.iter().any(|k| corners.contains(k)) {
                for (cover, other) in [(sides[a], sides[b]), (sides[b], sides[a])] {
                    if let (Some(cover), Some(other)) = (cover, other) {
                        rims.push(Rim { cover, other, ends });
                    }
                }
            }
        }
        rims
    }

    /// The faces `regions` are, each found by its coverage and a point inside it. `places` are their
    /// places in `known` ([`Known::find_all`]). `None` when a region has a source past `inputs` or no
    /// point inside it.
    pub(super) fn pick(&self, regions: &[&Region], places: &[usize], inputs: usize, known: &mut Known) -> Option<Picked> {
        let mut covers = vec![false; self.of_cover.len()];
        // The coverages in the order they first come in, and the faces found with their place in it.
        let mut order = vec![usize::MAX; self.of_cover.len()];
        let mut met = 0;
        let mut apart = HashSet::new();
        let mut found: Vec<(usize, usize)> = Vec::with_capacity(regions.len());
        for (r, &at) in regions.iter().zip(places) {
            if r.sources.iter().any(|&s| s >= inputs) {
                return None;
            }
            let place = known.regions.get_mut(at)?;
            let point = place.point?;
            if place.faces.as_ref().is_none_or(|(cover, _)| self.covers.lists.get(*cover) != Some(&r.sources)) {
                place.faces = self.at(&r.sources, point);
            }
            let Some((cover, faces)) = &place.faces else {
                apart.extend(&r.sources);
                continue;
            };
            if let (Some(c), Some(o)) = (covers.get_mut(*cover), order.get_mut(*cover)) {
                *c = true;
                if *o == usize::MAX {
                    *o = met;
                    met += 1;
                }
                found.extend(faces.iter().map(|&f| (*o, f)));
            }
        }
        found.sort_unstable();
        found.dedup();
        Some(Picked { covers, faces: found.into_iter().map(|(_, f)| f).collect(), apart })
    }

    /// The coverage by exactly `sources`, and its faces around `point`.
    fn at(&self, sources: &[usize], point: Point) -> Option<(usize, Vec<usize>)> {
        let mut sources = sources.to_vec();
        sources.sort_unstable();
        sources.dedup();
        let cover = self.covers.find(&sources)?;
        let range = self.of_cover.get(cover)?.clone();
        let around = |i: &usize| self.faces.get(*i).is_some_and(|f| f.bounds.contains(point) && f.path.winding(point) != 0);
        Some((cover, range.filter(around).collect()))
    }

    /// The contours of `faces`, one face after another.
    pub(super) fn contours(&self, faces: &[usize]) -> BezPath {
        let mut raw = BezPath::new();
        for f in faces.iter().filter_map(|&i| self.faces.get(i)) {
            raw.extend(f.path.iter());
        }
        raw
    }

    /// The faces that [`regions`] drops as slivers ([`is_sliver`]) when they lie next to a face with
    /// the coverage of one of the regions that are `picked`, and only shapes that cover those cover
    /// them, such as the overlap of two shapes that overlap by less than the precision. Without them,
    /// merging the faces on both sides of a sliver leaves a hairline gap between them. A sliver that
    /// touches none of `picked` stays a contour of its own in the merge, which drops it. A sliver with
    /// the coverage of a picked region goes in only when it shares an edge with one of `picked`.
    ///
    /// With `rest`, the merge is what is left of an input when other faces merge on their own: a
    /// sliver goes in only when that input covers it, and not when it has a corner on an edge between
    /// one of those faces and a face that only shapes that cover them cover, as it goes to their merge.
    ///
    /// Also returns the area of the slivers that share an edge with one of `picked` ([`beside`]).
    ///
    /// [`is_sliver`]: crate::boolean::is_sliver
    pub(super) fn slivers(&self, arr: &Arrangement, picked: &Picked, rest: Option<&Rest>) -> (Vec<usize>, f64) {
        let is_picked = |c: usize| picked.covers.get(c) == Some(&true);
        let mut next_to: Vec<(usize, usize)> =
            self.thin.iter().filter_map(|t| t.beside.iter().find(|(_, other)| is_picked(*other)).map(|(at, _)| (*at, t.cover))).collect();
        if next_to.is_empty() {
            return (Vec::new(), 0.0);
        }
        let list = |c: usize| self.covers.lists.get(c).map(Vec::as_slice).unwrap_or_default();
        let within = |c: usize, by: &[bool]| list(c).iter().all(|&i| by.get(i) == Some(&true));
        next_to.retain(|&(_, c)| rest.is_none_or(|r| list(c).contains(&r.shape)));
        // The inputs over those faces that cover none of the merged regions. The longest lists go
        // first, which leaves few inputs to look for in the others.
        let mut missing: Vec<usize> = next_to.iter().flat_map(|&(_, c)| list(c)).copied().collect();
        missing.sort_unstable();
        missing.dedup();
        missing.retain(|i| !picked.apart.contains(i));
        let mut lists: Vec<&[usize]> = picked.covers.iter().enumerate().filter(|(_, p)| **p).map(|(c, _)| list(c)).collect();
        lists.sort_unstable_by_key(|l| std::cmp::Reverse(l.len()));
        for l in lists {
            if missing.is_empty() {
                break;
            }
            missing.retain(|i| l.binary_search(i).is_err());
        }
        next_to.retain(|&(_, c)| list(c).iter().all(|i| missing.binary_search(i).is_err()));
        if next_to.is_empty() {
            return (Vec::new(), 0.0);
        }
        next_to.sort_unstable();
        // The ends of the edges along faces of `rest` whose slivers would go to their merge.
        let mut taken: HashSet<(u64, u64)> = HashSet::new();
        if let Some((merged, theirs)) = rest.and_then(|r| Some((&r.merged, r.picked.as_ref()?))) {
            let by = cover(merged, arr.rules.len());
            let corners: HashSet<(u64, u64)> =
                self.contours(&theirs.faces).elements().iter().filter_map(|el| el.end_point()).map(vertex_key).collect();
            for Rim { cover: c, other, ends } in &self.rims {
                if theirs.covers.get(*other) == Some(&true) && ends.iter().all(|k| corners.contains(k)) && within(*c, &by) {
                    taken.extend(ends);
                }
            }
        }
        let along_merged = |path: &BezPath| path.elements().iter().any(|el| el.end_point().is_some_and(|p| taken.contains(&vertex_key(p))));
        let ours = |i: &usize| self.faces.get(*i).is_some_and(|f| f.sliver && !along_merged(&f.path));
        let mut found: Vec<usize> = next_to.iter().filter_map(|(_, c)| self.of_cover.get(*c).cloned()).flatten().filter(ours).collect();
        // A picked region can be one of the slivers itself.
        for faces in [Some(picked), rest.and_then(|r| r.picked.as_ref())].into_iter().flatten().map(|p| &p.faces) {
            if found.is_empty() {
                break;
            }
            let regions: HashSet<usize> = faces.iter().copied().collect();
            found.retain(|i| !regions.contains(i));
        }
        if found.is_empty() {
            return (found, 0.0);
        }
        let paths: Vec<BezPath> = found.iter().filter_map(|&i| self.faces.get(i)).map(|f| f.path.clone()).collect();
        let beside = beside(&self.contours(&picked.faces), &paths);
        let area = paths.iter().zip(&beside).filter(|(_, b)| **b).map(|(p, _)| p.area().abs()).sum();
        // Slivers of a picked coverage and of one beside it can lie side by side away from the picked
        // faces, and together be wide enough to stay in the merge.
        let of_picked = |i: usize| is_picked(self.of_cover.partition_point(|range| range.end <= i));
        let mut touches = beside.into_iter();
        found.retain(|&i| touches.next() == Some(true) || !of_picked(i));
        (found, area)
    }

    /// The union of the faces `picked` and `slivers`, as [`unite_faces`] gives it for their contours.
    pub(super) fn unite(&self, picked: &Picked, slivers: Vec<usize>, tidy: &Tidy, snap: &std::cell::Cell<bool>) -> Option<PathData> {
        let mut faces = picked.faces.clone();
        faces.extend(slivers);
        match &self.seams {
            Some(seams) => seams.unite(&faces, tidy, snap),
            None => unite_faces(&self.contours(&faces), tidy, snap),
        }
    }
}

/// How the contours of an arrangement's faces share their edges. An edge between two merged faces
/// bounds nothing in any merge of both, so [`Self::unite`] leaves its two copies out before it
/// compares the points and edges of the contours, where [`unite_faces`] would find the pair and
/// drop it afterwards.
struct Seams {
    faces: Vec<SeamFace>,
}

/// A face's contours with their points welded.
struct SeamFace {
    /// The pieces of each contour, each with the face whose contour runs back along it.
    contours: Vec<Vec<(PathSeg, Option<usize>)>>,
    /// The largest coordinate of their points and handles.
    reach: f64,
}

impl Seams {
    /// `None` when a contour isn't closed, or coordinates are so large that a merge would compare
    /// points more coarsely than the width below which a face is a sliver.
    fn new(faces: &[Face], tidy: &Tidy) -> Option<Self> {
        let mut out: Vec<SeamFace> = Vec::with_capacity(faces.len());
        for f in faces {
            let welded = tidy.welds.as_ref().and_then(|w| w.weld_path(&f.path));
            let path = craft_geom::bez::explicit_moves(welded.as_ref().unwrap_or(&f.path));
            let mut contours = Vec::new();
            for (range, closed) in craft_geom::bez::subpaths(&path) {
                let pieces = craft_geom::bez::segments(path.elements().get(range)?);
                if !is_closed(&pieces, closed) {
                    return None;
                }
                contours.push(pieces.into_iter().map(|s| (s, None)).collect());
            }
            let reach = reach_of([path.as_ref()]).ok()?;
            out.push(SeamFace { contours, reach });
        }
        // The widest tolerance that a merge of some of the faces compares points and edges with.
        let tol = 16.0 * eps_within(out.iter().map(|f| f.reach).fold(0.0, f64::max)).ok()?;
        if tol > DEFAULT_PRECISION {
            return None;
        }
        let all = || {
            out.iter().enumerate().flat_map(|(f, face)| {
                let contours = face.contours.iter().enumerate();
                contours.flat_map(move |(i, pieces)| pieces.iter().enumerate().map(move |(k, (s, _))| ([f, i, k], s)))
            })
        };
        // A merge can move these points onto one another.
        let crowded = crowded(all().map(|(_, s)| s.start()), tol);
        // The pieces between each two points, by the point they start at and the one they end at.
        let mut between: HashMap<_, Vec<([usize; 3], PathSeg)>> = HashMap::new();
        for (at, s) in all() {
            let ends = (vertex_key(s.start()), vertex_key(s.end()));
            if ends.0 != ends.1 && !crowded.contains(&ends.0) && !crowded.contains(&ends.1) {
                between.entry(ends).or_default().push((at, *s));
            }
        }
        /// The most pieces from one point to another that are searched for the copy of a piece.
        const MOST: usize = 32;
        // The one piece that runs back along `s`, when a merge can take no other for it.
        let back = |s: &PathSeg| {
            let (from, to) = (to_seg(s.reverse()).c, (vertex_key(s.end()), vertex_key(s.start())));
            let near = |o: &PathSeg| {
                let o = to_seg(*o).c;
                o.p1.distance(from.p1) <= tol && o.p2.distance(from.p2) <= tol
            };
            let mut found = between.get(&to).filter(|v| v.len() <= MOST)?.iter().filter(|(_, o)| near(o));
            found.next().filter(|_| found.next().is_none())
        };
        // A run of several pieces within the tolerance of an edge, between the same two points, can
        // only enclose faces thinner than the tolerance with it: those keep all of their edges.
        let thin = |f: usize| faces.get(f).is_none_or(|f| f.sliver);
        let mut mates = Vec::new();
        for (at, s) in between.values().flatten() {
            if let Some((mate, o)) = back(s)
                && back(o).is_some_and(|(b, _)| b == at)
                && *o == s.reverse()
                && !thin(at[0])
                && !thin(mate[0])
            {
                mates.push((*at, mate[0]));
            }
        }
        for ([f, i, k], g) in mates {
            if let Some((_, mate)) = out.get_mut(f).and_then(|face| face.contours.get_mut(i)?.get_mut(k)) {
                *mate = Some(g);
            }
        }
        Some(Self { faces: out })
    }

    /// The contours of `faces` without the edges between two of them, whose ends go into `joined`
    /// ([`vertex_key`]). Two contours or more pass through such an end, so it is a junction of theirs.
    fn unshared(&self, faces: &[usize], joined: &mut HashSet<(u64, u64)>) -> Vec<Vec<PathSeg>> {
        let mut picked = vec![false; self.faces.len()];
        for &i in faces {
            if let Some(p) = picked.get_mut(i) {
                *p = true;
            }
        }
        // A contour left out whole still marks its corners as junctions.
        let mut left = Vec::new();
        for contour in faces.iter().filter_map(|&i| self.faces.get(i)).flat_map(|f| &f.contours) {
            let mut pieces = Vec::new();
            for &(s, mate) in contour {
                if mate.is_some_and(|m| picked.get(m) == Some(&true)) {
                    joined.extend([s.start(), s.end()].map(vertex_key));
                } else {
                    pieces.push(s);
                }
            }
            if !pieces.is_empty() {
                left.push(pieces);
            }
        }
        left
    }

    /// The union of `faces`, tidied with `tidy`, as [`unite_faces`] gives it for their contours.
    fn unite(&self, faces: &[usize], tidy: &Tidy, snap: &std::cell::Cell<bool>) -> Option<PathData> {
        let reach = faces.iter().filter_map(|&i| self.faces.get(i)).map(|f| f.reach).fold(0.0, f64::max);
        let tol = 16.0 * eps_within(reach).ok()?;
        let mut joined = HashSet::new();
        let left = self.unshared(faces, &mut joined);
        #[cfg(test)]
        PIECES_COMPARED.with(|n| n.set(n.get() + left.iter().map(Vec::len).sum::<usize>()));
        let (snapped, kept) = snap_pieces(left.iter().cloned(), tol);
        if copies_differ(&snapped, kept, &joined, tol) {
            snap.set(true);
        }
        let left: Vec<PathSeg> =
            if snap.get() { snapped.into_iter().flatten().map(|(s, ..)| s).collect() } else { left.into_iter().flatten().collect() };
        let contours = join_unshared(&left, true, tol.min(DEFAULT_PRECISION))?;
        let merged = normalize_bez(&contours, FillRule::NonZero).ok()?;
        Some(swept_again_to_path(&merged, tidy))
    }
}

/// Those of `points` ([`vertex_key`]) that have another within `tol`, and maybe some that have one
/// within three times as far.
fn crowded(points: impl Iterator<Item = Point>, tol: f64) -> HashSet<(u64, u64)> {
    let cell = |p: Point| ((p.x / tol).floor() as i64, (p.y / tol).floor() as i64);
    // The first point in each cell, and whether it has more.
    let mut grid: HashMap<(i64, i64), (Point, bool)> = HashMap::new();
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut crowded = HashSet::new();
    for p in points.filter(|p| seen.insert(vertex_key(*p))) {
        let (cx, cy) = cell(p);
        for c in (cx - 1..=cx + 1).flat_map(|x| (cy - 1..=cy + 1).map(move |y| (x, y))) {
            if let Some((q, more)) = grid.get(&c)
                && (*more || c == (cx, cy) || q.distance(p) <= tol)
            {
                crowded.extend([vertex_key(p), vertex_key(*q)]);
            }
        }
        // A cell keeps one of its points: they are all crowded once it has two.
        grid.entry((cx, cy)).and_modify(|(_, more)| *more = true).or_insert((p, false));
    }
    crowded
}

/// What merges ask of the regions they are given, found once for each region.
#[derive(Default)]
pub(super) struct Known {
    by_hash: HashMap<u64, Vec<usize>>,
    regions: Vec<KnownRegion>,
}

struct KnownRegion {
    path: PathData,
    /// A point inside it.
    point: Option<Point>,
    /// Its area and the length of its outline.
    size: Option<(f64, f64)>,
    /// Its coverage and the faces around `point` ([`Faces::at`]).
    faces: Option<(usize, Vec<usize>)>,
}

impl Known {
    /// The place of `region` in the list, which it joins when it is new.
    fn find(&mut self, region: &Region) -> usize {
        let mut hasher = std::hash::DefaultHasher::new();
        for a in region.path.subpaths.iter().flat_map(|sp| &sp.anchors) {
            vertex_key(a.p).hash(&mut hasher);
        }
        let same = self.by_hash.entry(hasher.finish()).or_default();
        if let Some(&at) = same.iter().find(|&&i| self.regions.get(i).is_some_and(|k| k.path == region.path)) {
            return at;
        }
        #[cfg(test)]
        REGIONS_MEASURED.with(|n| n.set(n.get() + 1));
        let point = crate::planar::interior_point(&region.path);
        self.regions.push(KnownRegion { path: region.path.clone(), point, size: None, faces: None });
        same.push(self.regions.len() - 1);
        self.regions.len() - 1
    }

    /// Forgets every region when there are more than `most`, which ends the use of the places that
    /// [`Self::find_all`] gave.
    pub(super) fn keep_within(&mut self, most: usize) {
        if self.regions.len() > most {
            *self = Self::default();
        }
    }

    /// The places of `regions` in the list ([`Self::find`]), one for each.
    pub(super) fn find_all(&mut self, regions: &[&Region]) -> Vec<usize> {
        regions.iter().map(|r| self.find(r)).collect()
    }

    /// A point inside the region at `at`.
    pub(super) fn point(&self, at: usize) -> Option<Point> {
        self.regions.get(at)?.point
    }

    /// The area of the region at `at` and the length of its outline.
    pub(super) fn size(&mut self, at: usize) -> Option<(f64, f64)> {
        let KnownRegion { path, size, .. } = self.regions.get_mut(at)?;
        Some(*size.get_or_insert_with(|| (crate::area(path, FillRule::NonZero), path.to_bezpath().perimeter(1e-6))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two pairs of squares that overlap, which make six coverages.
    fn pairs_of_squares() -> [Shape; 4] {
        [(0.0, 0.0), (15.0, 5.0), (60.0, 0.0), (70.0, 10.0)].map(|(x, y)| {
            let path = craft_geom::shapes::rectangle(craft_geom::Rect::new(x, y, x + 20.0, y + 20.0));
            Shape::new(path, FillRule::NonZero, 1)
        })
    }

    /// Every coverage of a batch whose contour pass fails gets its faces from a pass of its own.
    #[test]
    fn a_batch_that_fails_leaves_no_coverage_without_faces() {
        use crate::boolean::{CONTOUR_PASSES, FAILING_PASSES};
        let arr = arrangement(&pairs_of_squares(), DEFAULT_PRECISION).unwrap();
        let found = |failing: usize| {
            CONTOUR_PASSES.with(|n| n.set(0));
            FAILING_PASSES.with(|n| n.set(failing));
            let all = Faces::new(&arr);
            assert_eq!(FAILING_PASSES.with(std::cell::Cell::get), 0);
            let paths: Vec<BezPath> = all.faces.into_iter().map(|f| f.path).collect();
            (all.of_cover, paths, CONTOUR_PASSES.with(std::cell::Cell::get))
        };
        let (of_cover, paths, passes) = found(0);
        assert!(of_cover.len() == 6 && of_cover.iter().all(|r| !r.is_empty()), "{of_cover:?}");
        let again = found(1);
        assert_eq!((&again.0, &again.1), (&of_cover, &paths));
        assert!(again.2 > passes + 1, "the batch that failed has more than one coverage: {} passes", again.2);
    }

    /// A pass for one coverage finds the faces that the pass for its batch finds, so it can stand in
    /// for a batch that failed.
    #[test]
    fn a_pass_for_one_coverage_finds_its_faces() {
        let arr = arrangement(&pairs_of_squares(), DEFAULT_PRECISION).unwrap();
        let all = Faces::new(&arr);
        let (lists, sides) = coverages(&arr);
        assert_eq!(lists.len(), 6);
        for (cover, range) in all.of_cover.iter().enumerate() {
            let alone: Vec<BezPath> = Faces::of_one_cover(&arr, &sides, cover, lists.len()).into_iter().map(|f| f.path).collect();
            let batch: Vec<BezPath> = all.faces[range.clone()].iter().map(|f| f.path.clone()).collect();
            assert!(!alone.is_empty(), "{:?}", lists[cover]);
            assert_eq!(alone, batch, "{:?}", lists[cover]);
        }
    }

    #[test]
    fn a_shared_loop_marks_its_touch_on_the_outline_as_a_junction() {
        let corner = Point::new(0.0, 0.0);
        let mut plug = BezPath::new();
        plug.move_to(corner);
        plug.line_to((6.0, 2.0));
        plug.line_to((2.0, 6.0));
        plug.close_path();
        let mut frame = kurbo::Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.0);
        frame.extend(plug.reverse_subpaths());
        let faces = [frame, plug].map(|path| Face { bounds: path.bounding_box(), path, sliver: false });
        let tidy = Tidy::free(DEFAULT_PRECISION);
        let seams = Seams::new(&faces, &tidy).unwrap();
        let mut joined = HashSet::new();
        let left = seams.unshared(&[0, 1], &mut joined);
        assert_eq!(left.len(), 1);
        let ends = left.iter().flatten().flat_map(|s| [s.start(), s.end()]);
        assert_eq!(ends.filter(|&p| p == corner).count(), 2);
        assert!(joined.contains(&vertex_key(corner)));

        let mut raw = BezPath::new();
        raw.extend(faces.iter().flat_map(|f| f.path.iter()));
        let (snap, whole) = (std::cell::Cell::new(false), std::cell::Cell::new(false));
        let merged = seams.unite(&[0, 1], &tidy, &snap).unwrap();
        assert_eq!(merged, unite_faces(&raw, &tidy, &whole).unwrap());
        assert_eq!(snap, whole);
    }

    #[test]
    fn a_merge_at_large_coordinates_keeps_both_faces_without_seams() {
        let x = 5e10;
        let side = 1024.0;
        let shapes = [x, x + side].map(|left| {
            let path = craft_geom::shapes::rectangle(craft_geom::Rect::new(left, 0.0, left + side, side));
            Shape::new(path, FillRule::NonZero, 1)
        });
        let merger = FaceMerger::new(&shapes);
        let arr = merger.arr.as_ref().unwrap();
        let all = merger.faces.get_or_init(|| Faces::new(arr));
        assert_eq!(all.faces.len(), 2);
        let reach = reach_of(all.faces.iter().map(|f| &f.path)).unwrap();
        assert!(16.0 * eps_within(reach).unwrap() > DEFAULT_PRECISION);
        assert!(all.seams.is_none());

        let faces = regions_of(arr);
        assert_eq!(faces.len(), 2);
        let merged = merger.merge(&faces.iter().collect::<Vec<_>>());
        assert_eq!(merged.subpaths.len(), 1);
        let outline = merged.to_bezpath();
        for left in [x, x + side] {
            assert_ne!(outline.winding(Point::new(left + side / 2.0, side / 2.0)), 0);
        }
        assert!((outline.area().abs() - 2.0 * side * side).abs() < 1.0);
    }

    /// A point is crowded when any point lies within the tolerance, also one that shares its cell of
    /// the grid with an earlier point farther away. A point on its own is not.
    #[test]
    fn a_point_near_the_second_point_of_a_cell_is_crowded() {
        let points = [(0.1, 0.5), (0.9, 0.5), (1.2, 0.5), (9.0, 0.5)].map(Point::from);
        let found = crowded(points.into_iter(), 1.0);
        assert_eq!(points.map(|p| found.contains(&vertex_key(p))), [true, true, true, false]);
    }
}
