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

use craft_geom::{FillRule, PathData, SubPath};
use kurbo::{Affine, BezPath, CubicBez, ParamCurve, ParamCurveArclen, PathSeg, Point, Shape as _};
use linesweeper::topology::WindingNumber;

use crate::boolean::{DEFAULT_PRECISION, Seg, Tidy, eps_for, is_sliver, segs_to_subpath, snap_horizontals, tidy_segments, to_seg};
use crate::pathfinder::{Region, Shape};

mod adjacency;
mod graph;
mod index;
mod live_paint;
mod map;
mod shape_builder;

pub use adjacency::{Adjacency, MapEdge, MapFace, MapOutline, adjacency};
pub(crate) use graph::pin_ends;
#[cfg(test)]
use index::{Crossings, RectIndex, reference_budget, segment_footprint, work_done};
#[cfg(test)]
use live_paint::{contact_work, gap_grid, gap_grid_near, gap_search_work, joined};
pub use live_paint::{find_gaps, live_paint, live_paint_with_gaps, try_find_gaps, try_live_paint, try_live_paint_with_gaps};
pub use map::interior_point;
pub(crate) use map::{Map, Rest, map};
pub use shape_builder::{
    BuilderArrangement, SHAPE_BUILDER_MAX_GAP, SHAPE_BUILDER_MAX_MAP_EDGES, SHAPE_BUILDER_MAX_SEGMENTS, TooManyPieces, cut_out, encloses_area,
    has_open_path, run_around, shape_builder, shape_builder_with_gap,
};
pub(crate) use shape_builder::{builder_capped, gap_inputs};

/// The points where three or more edges of the planar map of `shapes` meet, an open path being an
/// edge there (traced there and back), so that where it crosses another path is one, as it is not in
/// the arrangement of the filled areas, where its way there and its way back cancel. `Ok(None)` when
/// the shapes draw nothing or the sweep fails; [`crate::PathOpsError::TooComplex`] past
/// [`SHAPE_BUILDER_MAX_SEGMENTS`] segments, [`SHAPE_BUILDER_MAX_MAP_EDGES`] pieces or the
/// [`Limits`](crate::Limits).
pub(crate) fn map_junctions(shapes: &[Shape], precision: f64) -> Result<Option<Vec<Point>>, crate::PathOpsError> {
    let segments: usize = shapes.iter().flat_map(|s| &s.path.subpaths).map(|sp| sp.segment_count()).sum();
    if segments > SHAPE_BUILDER_MAX_SEGMENTS {
        return Err(crate::PathOpsError::TooComplex);
    }
    match map::map_within(shapes, false, precision, SHAPE_BUILDER_MAX_MAP_EDGES) {
        Ok(m) => Ok(m.map(|m| m.junctions())),
        Err(TooManyPieces) => Err(crate::PathOpsError::TooComplex),
    }
}

#[cfg(test)]
mod tests;
