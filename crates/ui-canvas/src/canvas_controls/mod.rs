//! The canvas controls: leaves a `Canvas` body shows (`#[component(canvas_control)]`), and the contextual task bar
//! (`TaskBar`), a pattern a canvas body shows over its document.

mod words;

// Guides and smart guides.
pub(crate) mod guides;
pub(crate) mod smart_guides;
pub(crate) use smart_guides::{paint_lines, paint_measures};

pub use guides::{GuideCommands, GuideReadout, GuideStyle, Guides, GuidesOutput, reading};
pub use smart_guides::{Measure, SmartGuides, SmartGuidesStyle, SmartLine};
pub use words::CanvasControlWords;

// Selection outlines, grids and previews (canvas-controls-b).
mod bands;
pub(crate) mod grid;
pub(crate) mod line_preview;
pub(crate) mod marquee;
pub(crate) mod nav_column;
pub(crate) mod outline;
pub(crate) mod pixel_grid;
pub(crate) mod safe_margins;
pub(crate) mod task_bar;

pub use bands::{range_bands, rect_around};
pub use grid::{CanvasGrid, GridAxis, GridCrowding, GridLine, GridLines, GridStyle, MAX_LINES};

/// The pixel grid's device-pixel meshes, for the crate's trials.
#[doc(hidden)]
pub mod grid_mesh {
    pub use super::grid::{dash_texture, device_aligned, pixel_crossings, pixel_lines};
}
pub use line_preview::{LineGuideStyle, StraightLinePreview};
pub use marquee::{Marquee, MarqueeLook, MarqueeShape, MarqueeStyle, Run};
<<<<<<< HEAD
pub use nav_column::{NavColumn, NavColumnButton, NavColumnOutput, NavColumnStyle, NavDrag};
pub use outline::{HoverMask, HoverOutline, HoverShape, OutlineStyle, SelectionOutline, SelectionOutlineLook, line_run, path_runs};
=======
pub use outline::{HoverMask, HoverOutline, HoverShape, OutlineColor, OutlineStyle, SelectionOutline, SelectionOutlineLook, line_run, path_runs};
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
pub use pixel_grid::{GridSegment, PixelGrid, PixelGridStyle};
pub use safe_margins::{SafeMargins, SafeMarginsStyle};
pub use task_bar::{TaskBar, TaskBarCx, TaskBarDismiss, TaskBarGrip, TaskBarHang, TaskBarKind, TaskBarOutput, TaskBarPlace};
// End of canvas-controls-b.

// Brush overlays.
pub mod brush;

pub(crate) mod spelling_marks;
pub use spelling_marks::{SpellingMarks, SpellingMarksStyle};
