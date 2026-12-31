//! The curve editor: the tone curve value and its point rules, the graph, the preview and the gradient ramp.

pub(crate) mod editor;
pub(crate) mod graph;
mod model;
pub(crate) mod preview;
pub(crate) mod ramp;
#[cfg(feature = "suite")]
pub(crate) mod stories;
mod words;

pub use editor::{CurveEditor, CurveEditorOutput, CurveRows};
pub use graph::{CurveChannel, CurveGraph, CurveGraphOutput, CurveGraphStyle, CurvePlot, CurveSampler, PlotLook, PointHandles};
pub use model::{Curve, CurveDomain, CurveRules};
pub(crate) use preview::paint_preview;
pub use preview::{CurvePreview, CurvePreviewStyle};
pub use ramp::{ToneRamp, ToneRampStyle};
pub use words::CurveWords;
