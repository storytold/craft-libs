//! Live Paint planar maps: the faces and edges a set of paths divides the plane into.
//!
//! Unlike Pathfinder [`regions`](crate::regions), which splits the *filled areas* of closed shapes,
//! every path here is an edge, open ones included: three crossing lines enclose a triangle, a line
//! across a rectangle splits it in two, and an area enclosed by paths is a face whether or not
//! anything fills it.
//!
//! The sweep (`linesweeper`) only takes closed paths, so an open path goes in traced there and
//! back. Its two passes would cancel out as winding numbers, so the sweep counts boundary crossings
//! instead ([`Crossings`]), which never cancel. Faces are then walked on the planar graph of the
//! sweep's output segments; which inputs an edge came from and which fills cover a face are found
//! geometrically (the sweep's winding numbers can't be trusted once open paths and coincident
//! edges are in).
//!
//! The sweep runs in a sheared frame ([`SHEAR`]): it merges the two passes of a *horizontal* open
//! path as if they cancelled out, and in the sheared frame no edge drawn at a common angle (0°,
//! 45°, 90°…) is horizontal. The shear is by a power of two, so it maps typical coordinates
//! exactly and keeps exact coincidences (a corner on another shape's edge) exact.

use std::collections::HashMap;

use craft_geom::{FillRule, PathData, SubPath, signed_area};
use kurbo::{Affine, BezPath, CubicBez, ParamCurve, ParamCurveArclen, PathSeg, Point, Shape as _};
use linesweeper::topology::{Topology, WindingNumber};

use crate::boolean::{DEFAULT_PRECISION, Seg, Tidy, eps_for, is_sliver, segs_to_subpath, snap_horizontals, tidy_segments, to_seg};
use crate::pathfinder::{Region, Shape};

mod adjacency;
mod graph;
mod index;
mod live_paint;
mod map;
mod shape_builder;
mod touch;

pub use adjacency::{Adjacency, MapEdge, MapFace, MapOutline, adjacency};
#[cfg(test)]
use graph::{InputAnchors, past_leading};
pub(crate) use graph::{find, nearest_for, pin_ends};
#[cfg(test)]
use index::{Crossings, copy_mid, reference_budget, work_done};
pub(crate) use index::{RectIndex, segment_footprint};
pub use live_paint::{
    GapSearchReport, find_gaps, find_gaps_with_report, live_paint, live_paint_with_gaps, try_find_gaps, try_live_paint, try_live_paint_with_gaps,
};
#[cfg(test)]
use live_paint::{contact_work, first_crossings, gap_grid, gap_grid_near, gap_search_work, joined, spanned_marks};
pub use map::interior_point;
pub(crate) use map::{Map, Rest, filled_map, map};
pub use shape_builder::{
    BuilderArrangement, SHAPE_BUILDER_MAX_GAP, SHAPE_BUILDER_MAX_MAP_EDGES, SHAPE_BUILDER_MAX_SEGMENTS, TooManyPieces, cut_out, encloses_area,
    has_open_path, run_around, shape_builder, shape_builder_with_gap, shape_builder_with_gap_report, shape_builder_with_mixed_lines,
    shape_builder_with_sweep, try_shape_builder_with_gap_report, try_shape_builder_with_mixed_lines, try_shape_builder_with_sweep,
};
pub(crate) use shape_builder::{builder_capped, gap_inputs, inputs_with_gaps};
pub(crate) use touch::outlines_touch;

#[cfg(test)]
mod tests;
