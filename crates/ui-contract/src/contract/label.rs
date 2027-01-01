//! The label step (B2, 16.3): a side label's placement, label scope, scrub, double-click reset and reset dot. A
//! container with `ContainerProps.label` runs it in its body step and `PaintUi::labelled` runs it for one leaf
//! child, so the two line up and behave alike.

pub use crate::runtime::access::scope::FieldLabelRole;

pub(crate) mod column;
pub(crate) mod leaf;
mod place;
mod props;
mod step;

pub(crate) use column::{CaptionWidth, caption_column, caption_width};
pub use leaf::LabelStyle;
#[doc(hidden)]
pub use leaf::colon_of;
pub(crate) use place::{control_after, control_ahead, label_gap, with_tolerance};
pub(crate) use props::inside;
pub use props::{
    AfterInk, CaptionAlign, CaptionColon, CaptionColumn, CaptionInk, CellWidth, FieldLayout, FormControls, FormLabelColumn, GlyphColon, GlyphLabel,
    HeadCaptionColon, InsideLabel, InspectorLabelColumn, LabelGap, LabelKind, LabelPress, LabelScheme, LinkLabelInk, LinkLabelLook,
    LinkLabelUnderline, Scrub, SideLabel, UncaptionedRows, child_inset,
};
pub(crate) use step::{
    LabelIn, LeafLabel, Trailing, drops_inert, flow_leaf, in_column, leaf, leaf_under, report_after_reach, run, show_leaf_in_flow,
};
