# craft-pathops

Path operations for the Craft suite's 2D vector kernel (RFC-0030): booleans, Pathfinder operations, Shape Builder regions, Live Paint planar maps, offset path, outline stroke and simplify. Everything takes and returns `craft_geom::PathData`.

Carved from VectorCraft's `crates/pathops` and re-synced from storytold/vectorcraft@b62403e27be0383c38a8498e63bd6a51edf254b6, with its tests. VectorCraft's copy is retired by its RFC-0030 adoption PR.

## Booleans (curve-preserving)

```rust
pub enum BoolOp { Union, Intersect, Difference, Xor }
pub fn boolean(a: &PathData, a_rule: FillRule, b: &PathData, b_rule: FillRule, op: BoolOp) -> PathData;
pub fn try_boolean(.., precision: f64) -> Result<PathData, PathOpsError>; // errors on NaN/inf
pub fn boolean_n(paths: &[(&PathData, FillRule)], pred: impl Fn(&[bool]) -> bool) -> PathData;
pub fn unite_all(paths: &[(&PathData, FillRule)]) -> PathData;   // fast many-shape union
pub fn normalize(path: &PathData, rule: FillRule) -> PathData;   // resolve self-overlaps
pub fn area(path: &PathData, rule: FillRule) -> f64;             // exact filled area
```

The engine is `linesweeper` (a robust sweep line that works directly on cubic Béziers, so there's no polygon flattening). The sweep splits curves at intersections and y-extrema. Afterwards:

- pieces that lie on one input cubic are rebuilt exactly as a single sub-curve of that cubic;
- other smooth joints (for example, in stroker output) are refitted by least squares within `DEFAULT_PRECISION` (0.01 pt);
- collinear line pieces are merged;
- where the sweep cuts two crossing paths at points up to a sixteenth of the precision apart, the points become one anchor, in the same place in every contour through it;
- an anchor on a straight input edge lies exactly on it, at the x of an upright edge, at the y of a level one, or as close to a slanted line as coordinates allow. Where nearly parallel edges meet far from their crossing, the anchor lies on one of them, preferring an upright or level edge. Pieces up to sixteen times the sweep's tolerance long (1.6e-5 pt at usual sizes) stay where the sweep put them.
- the inputs' own anchors are always kept;
- slivers narrower than the precision are dropped.

Output contours are simple and consistently oriented: outer contours and holes wind in opposite directions, so the result fills the same under either fill rule. Open subpaths are closed implicitly because they're treated as filled.

## Pathfinder / Shape Builder

```rust
pub struct Shape { pub path: PathData, pub rule: FillRule, pub key: u64 } // key = paint identity
pub enum PathfinderOp { Unite, MinusFront, Intersect, Exclude, Divide, Trim, Merge, Crop, Outline, MinusBack }
pub fn pathfinder(op: PathfinderOp, shapes: &[Shape] /* back → front */) -> Vec<Shape>;

pub struct Region { pub path: PathData, pub sources: Vec<usize> }
pub fn regions(shapes: &[Shape]) -> Vec<Region>;            // all faces of the arrangement
pub fn region_at(shapes: &[Shape], p: Point) -> Option<Region>;
pub fn merge_regions(regions: &[&Region]) -> PathData;      // Shape Builder merge = union
pub fn shape_builder(shapes: &[Shape], edges: bool) -> BuilderArrangement;
pub fn shape_builder_with_gap(shapes: &[Shape], edges: bool, gap: f64) -> BuilderArrangement;
```

Each result takes its key as follows:

| Operation | Result |
|---|---|
| Unite, Intersect, Exclude, Minus Back | Takes the front-most key |
| Minus Front | Takes the back-most key |
| Divide | One shape per face, keyed by the front-most shape that covers the face |
| Trim | One shape for each object that is still visible |
| Merge | Joins touching visible parts that share a key; each connected component becomes one shape |
| Crop | Keeps the visible parts of the lower objects inside the front-most object |
| Outline | Returns open edge paths, split at every junction; coincident edges are de-duplicated, and each keeps the front-most key |

```rust
pub struct Weave { pub parts: Vec<Range<usize>>, pub raised: Vec<Raised> }
pub struct Raised { pub part: usize, pub area: PathData, pub rule: FillRule }
pub enum WovenSplit { Front, Order }
pub fn pathfinder_woven(op: PathfinderOp, shapes: &[Shape], weaves: &[Weave], precision: f64) -> Vec<Shape>;
pub fn regions_woven(shapes: &[Shape], weaves: &[Weave], precision: f64, split: WovenSplit) -> Vec<Region>;
pub fn try_pathfinder_woven(op: PathfinderOp, shapes: &[Shape], weaves: &[Weave], precision: f64) -> Result<Vec<Shape>, PathOpsError>;
pub fn try_regions_woven(shapes: &[Shape], weaves: &[Weave], precision: f64, split: WovenSplit) -> Result<Vec<Region>, PathOpsError>;
pub fn pathfinder_woven_outcome(op: PathfinderOp, shapes: &[Shape], weaves: &[Weave], precision: f64) -> (Vec<Shape>, Result<(), PathOpsError>);
pub fn regions_woven_outcome(shapes: &[Shape], weaves: &[Weave], precision: f64, split: WovenSplit) -> (Vec<Region>, Result<(), PathOpsError>);
```

`pathfinder_woven` takes a stack in which shapes pass over and under each other. A `Weave` names a run of the stack, its parts, and the areas in which a part is raised above the others; a later area is above an earlier one. A weave inside a part of another one comes before it in the list, and a later weave of the same shapes is above an earlier one. Divide, Trim, Merge, Crop, Hard Mix and Soft Mix use the shape that is in front in each place. The edge of an area splits a shape only where it changes which shape is in front. Crop crops to the last shape of the stack. The other operations use the order of the stack. `regions_woven` gives the faces with their shapes in that order; unite them with `merge_regions`, since `FaceMerger` does not know the edges that raised areas make.

`pathfinder_woven` and `regions_woven` give no shapes when the edges cross too often for the sweep or a coordinate is not finite. `try_pathfinder_woven` and `try_regions_woven` return a `PathOpsError` then, so that a caller can tell this from an operation that leaves nothing. Divide is an exception when the sweep refuses an open path: `pathfinder_woven` divides the filled areas without the open paths. `try_pathfinder_woven` gives those pieces too when the open paths cross too often and there are filled pieces, and returns `NonFinite` when a coordinate of an open path is not finite. `try_pathfinder_woven` also fails for Unite when one shape is refused, which `pathfinder_woven` leaves out of the union. When the sweep cannot tell the outlines of some of the faces of Divide, Trim, Merge, Crop, Hard Mix or Soft Mix, both `try_` functions return `Degenerate`, and `pathfinder_woven` and `regions_woven` give the other faces.

When the sweep refuses the shapes together with the raised areas, all of these functions combine the shapes in their plain stacking order. `pathfinder_woven_outcome` and `regions_woven_outcome` give the pieces together with a `PathOpsError` then. For the `try_` functions, leaving out the raised areas is no error, and they fail only when the shapes cannot be combined without the areas either. `pathfinder_woven_outcome` also gives the pieces and the error when Divide leaves open paths out.

## Live Paint

```rust
pub fn live_paint(shapes: &[Shape] /* back → front */) -> (Vec<Region>, Vec<Shape>); // (faces, edges)
pub fn interior_point(path: &PathData) -> Option<Point>;
```

Unlike `regions`, which splits the filled areas of closed shapes, `live_paint` treats every path as an edge, open paths included. Three crossing lines enclose a triangle, a line across a rectangle splits it in two, and an area enclosed by paths becomes a face even when nothing fills it. Each face lists the inputs whose fill covers it; the list is empty for an area that is only enclosed by paths. Each edge is a piece of a path, split wherever another path meets it, and keeps the key of the front-most input it lies on.

`shape_builder` gives the Shape Builder's regions. With closed paths only, these include the filled areas and unfilled pockets their outlines enclose, and a path that crosses itself divides its filled area along its own outline: a five-pointed star drawn in one stroke has six regions. Once an open path is among them, they are the `live_paint` faces, so a stroke-only line across a shape splits it and lines can enclose a region of their own. `BuilderArrangement` holds the regions, open-path pieces, optional outline edges, and covered line pieces, keyed by their original input index. The caller closes any open path whose fill should count. Outlines that touch at a point without crossing, to within 1.6e-5 (more for coordinates past 70 million), share an anchor there, so three circles that touch each other enclose a fourth region; this holds for `live_paint` and `adjacency` too. Art so dense that the search for these contacts, or the sweep with the shared anchors, would exceed its work limit is mapped without them. Inputs with more than `SHAPE_BUILDER_MAX_SEGMENTS` segments fall back to the filled areas. When the paths cross each other so often that the sweep cuts them into more than `SHAPE_BUILDER_MAX_MAP_EDGES` pieces, it skips the full map and returns only the regions of the filled areas, which are capped on their own: a filled shape apart from open paths that cross too often still has its region.

`shape_builder_with_gap` and `live_paint_with_gaps` use the same gap detector. A positive gap length bridges loose open ends and near approaches between disjoint closed contours, including almost-tangent circles. The closed-contour search samples and refines actual curve points and inserts at most one bridge per contour pair; it can miss an approach, but never intentionally bridges farther than the requested distance. An open path that already joins both ends of a near approach's bridge, along a way less than eight times the bridge's length, closes it, so a line added across each gap is not found again. Temporary bridges divide the faces, including filled ones, but are not returned as artwork. A zero gap keeps ordinary behavior. If the closed-contour search or the loose-end search exceeds its work budget, `try_find_gaps` and `try_live_paint_with_gaps` return `TooManyPieces`. `find_gaps`, `live_paint_with_gaps`, Shape Builder, and `FaceMerger::with_gap` use only the other search's gaps in that case.

```rust
pub struct Adjacency { pub faces: Vec<MapFace>, pub edges: Vec<MapEdge>, pub slivers: Vec<PathData>, pub outlines: Vec<MapOutline> }
pub struct MapEdge { pub path: PathData, pub sources: Vec<usize>, pub left: Option<usize>, pub right: Option<usize>, pub piece: usize }
pub fn adjacency(shapes: &[Shape], precision: f64) -> Option<Adjacency>;
```

`adjacency` maps the paths as `live_paint` does and also reports, for each edge, every input it lies on and the faces on its left and right as it runs along its path (document coordinates, y down). A line drawn on top of another keeps both inputs on the edge, whatever the input order. A piece of line that ends inside a face has that face on both sides. Faces narrower than `precision` are listed as slivers, and `outlines` holds the outer boundary of each connected piece of the paths. It returns `None` for more than `SHAPE_BUILDER_MAX_SEGMENTS` segments, non-finite input or a `precision` that is not a positive number.

## Offset / stroke

```rust
pub use kurbo::{Cap, Join};
pub fn offset_path(path: &PathData, delta: f64, join: Join, miter_limit: f64) -> PathData; // delta < 0 insets
pub fn try_offset_path(path: &PathData, delta: f64, join: Join, miter_limit: f64) -> Result<PathData, PathOpsError>;
pub fn outline_stroke(path: &PathData, width: f64, cap: Cap, join: Join, miter_limit: f64) -> PathData;
```

`outline_stroke` passes the path to `kurbo::stroke` and then normalizes the result, which removes the overlaps at joins. `offset_path` computes `fill ∪ stroke(2|d|)` for a positive offset and `fill − stroke(2|d|)` for a negative one.

## Path editing

```rust
pub fn simplify(path: &PathData, tolerance: f64) -> PathData;
pub fn simplify_with(path: &PathData, opts: &SimplifyOptions) -> PathData; // tolerance, corner_angle_deg, straight_lines
pub fn smooth(path: &PathData, amount: f64) -> PathData;
pub fn remove_redundant_points(path: &PathData, tolerance: f64) -> PathData;
pub fn add_anchor_points(path: &PathData) -> PathData;
pub fn average(path: &PathData, selection: &[(usize, usize)], axis: AverageAxis) -> PathData;
pub fn join(paths: &[PathData], tolerance: f64) -> PathData;
pub fn split_into_grid(rect: Rect, rows: usize, cols: usize, gutter: f64) -> Vec<PathData>;
```

`simplify` fits least-squares cubics with fixed end tangents, then reparameterizes with Newton steps and splits at the point of worst error. Any anchor that turns more than the corner threshold (30° by default) stays a corner.

## Limits

Every boolean, Pathfinder operation, region map and normalization goes through the same sweep. The `try_` functions
(`try_boolean`, `try_normalize`, `try_unite_all`, …) refuse input it can't sweep with a [`PathOpsError`](src/lib.rs)
rather than answering with part of the art missing. The others have no error to return: `boolean`, `normalize` and
`area` answer an empty path or 0, and `unite_all` leaves a refused input out of the union, or answers an empty path
when the inputs together are refused. `pathfinder` and `regions` give the faces that could be found.

- `NonFinite`: a coordinate is NaN or infinite.
- `Degenerate`: the coordinates are so large that the sweep's tolerance would pass one unit (`MAX_SWEEP_EPS`), so
  features thinner than it would collapse. On rare near-degenerate input the sweep can give the areas around a point
  winding numbers that contradict each other, which is `Degenerate` too. So is a panic inside the sweep (on native
  builds; on the web a panic aborts).
- `OpenPath`: the sweep could not form closed contours from what it was given (open subpaths are closed before it).
- `TooComplex`: more than [`MAX_SEGMENT_PAIRS`](src/budget.rs) pairs of segments have overlapping bounds. They
  are counted exactly before the sweep, in O(n log n). This bounds what the sweep is given, not how many times the
  segments cross: a compact path that crosses itself many times can stay under it and still take seconds.
  When many segments of a non-zero path overlap and no contour cancels another, neighboring contours are united
  first and then those unions with each other, so no sweep finds the crossings of all of them. Where that saves less
  than half of the overlapping pairs, as with bars that cross, or a hole is not found with the contour around it, the
  path is swept at once.
  `try_normalize_in_parts` also unites a non-zero path past the limit that way. It refuses the path when contours cancel
  each other, when there are fewer than four, when the sweeps of the parts together pass the limit, or when more pairs
  of a curve of the result and a curve of the path than the limit have overlapping bounds. Small shapes inside many
  copies of a ring can do that.

Results are refitted within the precision (`DEFAULT_PRECISION`, unless `try_boolean`, `unite_all_with`,
`try_unite_all_with` or `pathfinder_with` is given one) and contours thinner than it on average are dropped as slivers
(see Booleans above).

## Caveats

- The sweep is `linesweeper` 0.5 with this workspace's fixes (`vendor/linesweeper`, listed in its `SOURCE.json`). A crate taking `craft-pathops` from git does not inherit this workspace's `[patch.crates-io]`, so it must patch `linesweeper` to this repository's `vendor/linesweeper` itself; crates.io's 0.5.0 lacks those fixes.

- linesweeper is still in beta. When two identical curves overlap, the sweep can leave a tiny lens between them; the sliver filter removes it.
- The Outline op finds split points by snapping to arrangement junctions with a small tolerance.
- The quality of offsets depends on kurbo's parallel-curve stroker. Its output is refitted, so offset results have more anchors than boolean results.

## Add-on geometry

The public `addons` module exposes geometry used by VectorCraft's built-in add-ons.

- `addons::cleanup` removes collinear anchors, merges duplicate anchors, groups nearby points, retracts tiny handles, closes nearly closed paths, and rejoins path pieces.
- `addons::keep_shape` removes anchors and refits neighboring handles to preserve the outline within a tolerance.
- `addons::pathtools` provides anchor smoothing and spacing, path measurements, extension and trimming, crossing and insertion points, sliding anchors, shared-edge merging, dashes, smooth bridges, common tangents, and tangent and inscribed circles. Its `shapes` module generates re-editable parametric shapes.
- `addons::segment_reshape` bends a path segment by moving a point on it.
- `addons::pen` provides the Smart Pen's straight and curved segment geometry and point edits.
- `addons::stencil` forms stencil bridges that keep islands attached.

## Other exported utilities

- `simplify_part` and `smooth_part` refit selected runs of path segments while retaining their end anchors. They return the edited path and the remapped selection in `SimplifiedPart`.
- `fit_cubics` and `fit_cubics_through` fit Bézier curves to polyline and smooth-curve samples respectively.
- `stroke_region` combines filled stroke outlines into one path, removing overlaps and refitting the curves. Slivers of an outline that are wound the other way than the rest and no wider than 0.02 point can count as covered. It leaves out an outline that cannot be swept, and returns an empty path when the outlines together cannot be swept. `try_stroke_region` returns a `PathOpsError` in both cases.
- `thinner_than` and `thinner_than_within` test whether the filled outline is everywhere thinner than the specified circle diameter. They support identifying hairline slivers.
- `trap_band` constructs the strip by which one filled area spreads into an adjoining one for print trapping. `try_trap_band` returns a `PathOpsError` when the shapes cannot be combined, where `trap_band` returns an empty path.
