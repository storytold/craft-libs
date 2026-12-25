//! Content-Aware Fill's fill-area edits.

use serde::{Deserialize, Serialize};

use craft_behavior::geometry::selection_op::SelectionOperation;

/// Edge options carried by a fill-area lasso. An old serialized edit without either field remains hard-edged.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LassoEdges {
    /// The feather radius in document pixels.
    #[serde(default, skip_serializing_if = "zero_feather")]
    pub feather: f64,
    /// Whether the polygon uses subpixel coverage.
    #[serde(default, skip_serializing_if = "no_anti_alias")]
    pub anti_alias: bool,
}

impl Default for LassoEdges {
    fn default() -> Self {
        Self { feather: 0.0, anti_alias: true }
    }
}

fn zero_feather(feather: &f64) -> bool {
    *feather == 0.0
}

fn no_anti_alias(anti_alias: &bool) -> bool {
    !*anti_alias
}

/// One edit of the fill area, in order: a Lasso polygon with its operation, or Expand and
/// Contract by 1..=100 pixels. Serialised as PhotoCraft's `fillEdits` entries
/// (`{"op": "add", "points": […]}`, `{"op": "expand", "by": 4}`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
#[non_exhaustive]
pub enum FillAreaEdit {
    /// Replaces the fill area with the polygon `points`.
    #[non_exhaustive]
    New {
        /// Points.
        points: Vec<[f64; 2]>,
        /// Polygon edge coverage.
        #[serde(flatten)]
        edges: LassoEdges,
    },
    /// Adds the polygon `points` to the fill area.
    #[non_exhaustive]
    Add {
        /// Points.
        points: Vec<[f64; 2]>,
        /// Polygon edge coverage.
        #[serde(flatten)]
        edges: LassoEdges,
    },
    /// Subtracts the polygon `points` from the fill area.
    #[non_exhaustive]
    Subtract {
        /// Points.
        points: Vec<[f64; 2]>,
        /// Polygon edge coverage.
        #[serde(flatten)]
        edges: LassoEdges,
    },
    /// Intersects the fill area with the polygon `points`.
    #[non_exhaustive]
    Intersect {
        /// Points.
        points: Vec<[f64; 2]>,
        /// Polygon edge coverage.
        #[serde(flatten)]
        edges: LassoEdges,
    },
    /// Grows the fill area by `by` pixels.
    #[non_exhaustive]
    Expand {
        /// By.
        by: f64,
    },
    /// Shrinks the fill area by `by` pixels.
    #[non_exhaustive]
    Contract {
        /// By.
        by: f64,
    },
}

impl FillAreaEdit {
    /// A polygon needs this many points.
    const LASSO_MIN_POINTS: usize = 3;
    /// Expand and Contract's range in pixels.
    pub const GROW_RANGE: (f64, f64) = (1.0, 100.0);

    /// The Lasso's edit for a closed polygon with `operation`; `None` under 3 points.
    pub fn lasso(operation: SelectionOperation, points: Vec<[f64; 2]>) -> Option<FillAreaEdit> {
        // pc: crates/ui-egui/src/dialogs/caf_ui/controls.rs:118-141 (3 points or more; the ops
        // are caf_ui.rs:96 `LASSO_OPS`).
        if points.len() < Self::LASSO_MIN_POINTS {
            return None;
        }
        let edges = LassoEdges { feather: 0.0, anti_alias: false };
        Some(match operation {
            SelectionOperation::Add => FillAreaEdit::Add { points, edges },
            SelectionOperation::Subtract => FillAreaEdit::Subtract { points, edges },
            SelectionOperation::Intersect => FillAreaEdit::Intersect { points, edges },
            // An operation the library adds later replaces the fill area, as the bar's New does.
            _ => FillAreaEdit::New { points, edges },
        })
    }

    /// Attaches the workspace's edge options to a polygon, leaving a grow operation alone.
    pub(super) fn set_lasso_edges(&mut self, options: LassoEdges) {
        match self {
            Self::New { edges, .. } | Self::Add { edges, .. } | Self::Subtract { edges, .. } | Self::Intersect { edges, .. } => *edges = options,
            Self::Expand { .. } | Self::Contract { .. } => {}
        }
    }

    /// Expand or Contract by `by`, clamped to 1..=100.
    pub fn grow(expand: bool, by: f64) -> FillAreaEdit {
        // pc: crates/ui-egui/src/dialogs/caf_ui/view.rs:62-69 (the buttons and the field,
        // range 1..=100), controls.rs:72-75 (the control channel's clamp). A non-finite amount
        // falls to the least.
        let by = if by.is_finite() { by.clamp(Self::GROW_RANGE.0, Self::GROW_RANGE.1) } else { Self::GROW_RANGE.0 };
        if expand { FillAreaEdit::Expand { by } } else { FillAreaEdit::Contract { by } }
    }

    /// The points the edit carries, against `FillLimits::points`.
    pub fn points_len(&self) -> usize {
        match self {
            FillAreaEdit::New { points, .. }
            | FillAreaEdit::Add { points, .. }
            | FillAreaEdit::Subtract { points, .. }
            | FillAreaEdit::Intersect { points, .. } => points.len(),
            FillAreaEdit::Expand { .. } | FillAreaEdit::Contract { .. } => 0,
        }
    }
}
