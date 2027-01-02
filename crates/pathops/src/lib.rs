//! Path operations for the Craft suite's 2D vector kernel (RFC-0030), carved from VectorCraft:
//! booleans (Pathfinder), shape builder regions, offset, outline stroke and simplify.
//!
//! Booleans are curve-preserving: `linesweeper`'s robust sweep-line works directly on cubic
//! Béziers, and the pieces it splits curves into are refitted afterwards so results carry few
//! anchors. See the crate README for the API overview.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![doc(test(attr(forbid(unsafe_code))))]

pub mod addons;
mod boolean;
mod budget;
mod edit;
mod fit;
mod halves;
mod offset;
mod pathfinder;
mod planar;
mod scanline;
mod straight;
mod sweep_axis;
mod thickness;
mod trap;
mod weld;

pub use boolean::{
    BoolOp, DEFAULT_PRECISION, area, boolean, boolean_n, normalize, try_area, try_boolean, try_boolean_checked, try_boolean_n, try_normalize,
    try_normalize_in_parts, try_unite_all, try_unite_all_with, unite_all, unite_all_with,
};
pub use edit::{
    AverageAxis, MAX_GRID_CELLS, SIMPLIFY_LEVEL, SMOOTH_AUTO_LEVEL, START_SNAP, SimplifiedPart, SimplifyOptions, add_anchor_points,
    auto_simplify_level, average, join, refitted_key_anchor, refitted_key_anchor_where, remove_anchor, remove_anchors, remove_redundant_points,
    simplify, simplify_level_tolerance, simplify_part, simplify_with, simplify_with_origin, smooth, smooth_level, smooth_level_with_origin,
    smooth_options, smooth_part, split_into_grid, start_nearest, start_nearest_with_anchors,
};
pub use fit::{fit_cubics, fit_cubics_through};
pub use offset::{Cap, Join, MAX_OFFSET_SEGMENT_PAIRS, offset_path, outline_stroke, stroke_region, try_offset_path, try_stroke_region};
pub use pathfinder::{
    FaceMerger, FilledSweep, PathfinderOp, Raised, Region, Shape, Weave, WovenSplit, merge_regions, pathfinder, pathfinder_with, pathfinder_woven,
    pathfinder_woven_outcome, region_at, regions, regions_with, regions_within, regions_woven, regions_woven_outcome, try_pathfinder_with,
    try_pathfinder_woven, try_regions_woven,
};
pub use planar::{
    Adjacency, BuilderArrangement, GapSearchReport, MapEdge, MapFace, MapOutline, SHAPE_BUILDER_MAX_GAP, SHAPE_BUILDER_MAX_MAP_EDGES,
    SHAPE_BUILDER_MAX_SEGMENTS, TooManyPieces, adjacency, cut_out, encloses_area, find_gaps, find_gaps_with_report, has_open_path, interior_point,
    live_paint, live_paint_with_gaps, run_around, shape_builder, shape_builder_with_gap, shape_builder_with_gap_report,
    shape_builder_with_mixed_lines, shape_builder_with_sweep, try_find_gaps, try_live_paint, try_live_paint_with_gaps,
    try_shape_builder_with_gap_report, try_shape_builder_with_mixed_lines, try_shape_builder_with_sweep,
};
pub use thickness::{MAX_DOCUMENT_THICKNESS_WORK, MAX_THICKNESS_PIECES, ThicknessBudget, thinner_than, thinner_than_within};
pub use trap::{TRAP_HEIGHT_WIDTH_RANGE, TRAP_MAX_WIDTH, TRAP_MIN_WIDTH, trap_band, try_trap_band};

/// Errors from fallible operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PathOpsError {
    #[error("input contains NaN or infinite coordinates")]
    NonFinite,
    #[error("input path could not be closed")]
    OpenPath,
    #[error("the shapes are too degenerate to combine")]
    Degenerate,
    #[error("the shapes cross themselves and each other too often to combine")]
    TooComplex,
}
