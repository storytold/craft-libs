//! [`WarpGrid`]: the mesh of a warp (PhotoCraft's Edit › Transform › Warp) on a canvas: patch
//! boundaries, anchors and their handles, dragged by the pointer and moved from the keyboard.
//!
//! Beside it: the Warp group of the options bar ([`WarpFields`]), Puppet Warp ([`pin`]),
//! Perspective Warp ([`perspective`]), the Cylinder warp's editor ([`CylinderWarp`]), a preset style's bend handle
//! ([`WarpBend`]) and the one painter of a deformed mesh's lines
//! (`MeshLines`).

pub(crate) mod bend;
pub(crate) mod cylinder;
pub(crate) mod fields;
pub(crate) mod grid;
pub(crate) mod mesh;
mod model;
pub mod perspective;
pub mod pin;
#[cfg(feature = "suite")]
pub(crate) mod stories;

pub use bend::{WarpBend, WarpBendOutput, WarpBendRule, WarpBendStyle, WarpBendWords};
pub use cylinder::{CylinderHandle, CylinderValues, CylinderWarp, CylinderWarpOutput, CylinderWarpStyle};
pub use fields::{WarpFieldValues, WarpFields, WarpFieldsEdit, WarpFieldsOutput, WarpFieldsWords, WarpGridChoice, WarpStyleEntry};
pub use grid::{
    GUIDE_LINES_MAX, POINT, SURFACE, WarpGrid, WarpGridOutput, WarpGridStyle, WarpGuides, WarpGuidesShow, WarpRule, WarpSurface, WarpWords,
};
pub(crate) use mesh::MeshLines;
pub use mesh::MeshLinesStyle;
pub use model::{WarpEdit, WarpMesh, WarpSide, WarpSplit};
