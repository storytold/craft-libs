//! The surround panner.

use std::ops::RangeInclusive;

use craft_behavior::Mixed;
use craft_ui::contract::{Bind, EditResponse, Pattern, Props};
use craft_ui::runtime::env::Label;
use egui::Ui;

/// A square relative `PointPicker` with five speakers painted (reset `[0, 100]`), and beside it the Center and LFE inline
/// fields. Left, right and centre are physical sides, so the panner does not mirror in RTL.
#[must_use = "show the panner with `show`"]
#[allow(dead_code)] // P3(audio-w2): au.C15
#[derive(Pattern, Props)]
pub struct SurroundPanner<'a> {
    label: Label,
    point: Bind<'a, [f64; 2]>,
    /// The Center level, edited in an inline field.
    #[prop]
    center: Option<Bind<'a, f64>>,
    /// The LFE level, edited in an inline field.
    #[prop]
    lfe: Option<Bind<'a, f64>>,
    /// The LFE field's range.
    #[prop]
    lfe_range: RangeInclusive<f64>,
}

impl<'a> SurroundPanner<'a> {
    /// A panner named `label` editing `point`.
    // Chosen in stage 1 (the contract gives no `new`); writers confirm.
    pub fn new(label: impl Into<Label>, point: Bind<'a, [f64; 2]>) -> Self {
        let _ = (label.into(), point);
        todo!("au.C15")
    }

    /// Draws the panner.
    pub fn show(self, ui: &mut Ui) -> SurroundPannerOutput {
        let _ = ui;
        todo!("au.C15")
    }
}

/// What [`SurroundPanner::show`] returns.
pub struct SurroundPannerOutput {
    /// The point picker's edit.
    pub point: EditResponse<[Mixed<f64>; 2]>,
    /// The Center value committed this pass.
    pub center: Option<f64>,
    /// The LFE value committed this pass.
    pub lfe: Option<f64>,
}
