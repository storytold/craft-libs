//! Stories of the Adjustments panel: every kind, and an app's subset in its own order.

use super::{AdjustmentKind, AdjustmentsPanel};
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

#[story(AdjustmentsPanel<'static>, covers = [Default], drive = Drive::Never, title = "Every adjustment")]
fn adjustments_panel(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    AdjustmentsPanel::new("Add an adjustment").show(ui).into()
}

/// Every adjustment with its name under its icon, in groups, two of them greyed in place.
#[story(AdjustmentsPanel<'static>, covers = [], drive = Drive::Never, title = "Tiles with names")]
fn adjustments_panel_tiles(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let disabled = [(AdjustmentKind::Grain, Some("not available in Grayscale mode".into())), (AdjustmentKind::HueSaturation, None)];
    AdjustmentsPanel::new("Add an adjustment").disabled(&disabled).tiles().show(ui).into()
}

/// An app that offers six adjustments, in its own order.
#[story(AdjustmentsPanel<'static>, covers = [], drive = Drive::Never, title = "A subset in the app's order")]
fn adjustments_panel_subset(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    const SUBSET: [AdjustmentKind; 6] = [
        AdjustmentKind::Curves,
        AdjustmentKind::Levels,
        AdjustmentKind::Invert,
        AdjustmentKind::HueSaturation,
        AdjustmentKind::Threshold,
        AdjustmentKind::BrightnessContrast,
    ];
    AdjustmentsPanel::new("Add an adjustment").kinds(&SUBSET).show(ui).into()
}

/// A document that refuses two adjustments: their buttons are greyed in place, one with its reason.
#[story(AdjustmentsPanel<'static>, covers = [], drive = Drive::Never, title = "Two adjustments not available")]
fn adjustments_panel_disabled(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let disabled = [(AdjustmentKind::ColorBalance, Some("not available in Grayscale mode".into())), (AdjustmentKind::Vibrance, None)];
    AdjustmentsPanel::new("Add an adjustment").disabled(&disabled).show(ui).into()
}
