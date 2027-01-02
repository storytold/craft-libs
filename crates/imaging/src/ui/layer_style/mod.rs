//! The Layer Style dialog body ([`LayerStyleDialog`]): the effect list, the Styles page, the Blending Options page with
//! its [`BlendIfBar`]s, and the effect pages drawn from the [`EffectSpec`](crate::layer_style::EffectSpec) tables, with
//! [`ContourField`]s for contours and [`GradientField`]s for gradients.
//!
//! The dialog reads a [`LayerStyleDraft`](crate::layer_style::LayerStyleDraft) (the model in [`crate::layer_style`],
//! without egui). The host owns the dialog frame, the draft, the engine and the preview; the dialog reports the edits and
//! asks for colours, presets, contour files, gradient preset actions
//! ([`LayerStyleAsk::Gradient`]) and the host's Gradient Editor ([`LayerStyleAsk::EditGradient`]). The edit's value is the [`LayerStyle`](crate::layer_style::LayerStyle)
//! alone; the page, the Preview check, the Blend If channel and the Name field's text are reported beside it
//! ([`LayerStyleOutput::page`], [`LayerStyleOutput::name`] and the other two), so the host's undo never moves them.
//!
//! ```ignore
//! use craft_imaging::layer_style::LayerStyleDraft;
//! use craft_imaging::ui::layer_style::LayerStyleDialog;
//!
//! let out = LayerStyleDialog::new("Layer Style", &draft, &channels).blend_modes(&modes).show(ui);
//! out.apply_view(&mut draft); // the page, Preview and Blend If channel (the draft's view state) and the Name text
//! if let Some(value) = out.edit.value() {
//!     draft.style = value.clone();
//! }
//! if let Some(request) = out.pick_color {
//!     // Open the colour picker; its answer: LayerStyleDialog::set_color(&mut draft, &request.key, colour).
//! }
//! ```

pub(crate) mod blend_if;
mod blending;
pub(crate) mod contour;
pub(crate) mod dialog;
pub(crate) mod gradient;
pub(crate) mod hosted;
mod labels;
mod list;
pub(crate) mod page;
#[cfg(feature = "suite")]
pub(crate) mod stories;
mod styles;

pub use blend_if::{BlendIfBar, BlendIfWords};
pub use contour::{
    ContourAction, ContourEditorDialog, ContourField, ContourFieldOutput, ContourKey, ContourRequest, ContourSampler, ContourWords, contour_source,
    from_curve, to_curve,
};
pub use dialog::{LayerStyleDialog, LayerStyleOutput};
pub use gradient::{
    GradientAction, GradientField, GradientFieldOutput, GradientFieldWords, GradientKey, GradientPresetGroup, GradientRequest, GradientView,
};
pub use hosted::{HostedLayerStyle, LayerStyleAnswer, LayerStyleAsk, PreviewSwatchStyle};
pub use labels::LayerStyleWords;
pub use list::LayerStyleCommand;
pub use page::PatternPickerFn;

pub use crate::layer_style::LayerStylePage;
