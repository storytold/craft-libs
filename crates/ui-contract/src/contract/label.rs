//! The label step (B2, 16.3): a side label's placement, label scope, scrub, double-click reset and reset dot. A
//! container with `ContainerProps.label` runs it in its body step and `PaintUi::labelled` runs it for one leaf
//! child, so the two line up and behave alike.

pub use crate::runtime::access::scope::FieldLabelRole;

mod column;
pub(crate) mod leaf;
mod place;
mod props;
mod step;

pub(crate) use column::{CaptionWidth, caption_column};
#[doc(hidden)]
pub use leaf::colon_of;
pub(crate) use place::{control_after, label_gap};
pub(crate) use props::inside;
pub use props::{
<<<<<<< HEAD
    AfterInk, CaptionColumn, CaptionInk, CellWidth, FieldLayout, GlyphColon, GlyphLabel, InsideLabel, LabelGap, LabelKind, LabelPress, LabelScheme,
    LinkLabelInk, LinkLabelUnderline, Scrub, SideLabel, child_inset,
=======
    AfterInk, CaptionAlign, CaptionColon, CaptionColumn, CaptionInk, CellWidth, FieldLayout, FormControls, FormLabelColumn, GlyphColon, GlyphLabel,
    HeadCaptionColon, InsideLabel, InspectorLabelColumn, LabelGap, LabelKind, LabelPress, LabelScheme, LinkLabelInk, LinkLabelUnderline, Scrub,
    SideLabel, UncaptionedRows,
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
};
pub(crate) use step::{LabelIn, LeafLabel, Trailing, flow_leaf, in_column, leaf, leaf_under, report_after_reach, run, show_leaf_in_flow};
