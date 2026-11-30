//! `LabelColumn` rows: the label aligned to the control's first baseline from last pass.

use crate::runtime::layout_memory;
use crate::runtime::memory::sub;
use craft_behavior::{Flow, LabelColumn, LabelPlacement};
use craft_theme::ControlSize;
use egui::{Id, Ui, Vec2};

/// Places a label of `label` size with baseline `label_baseline` and the control of `size` of the row `id` in `flow`'s
/// rect. The label's baseline follows the control baseline `record_control_baseline` stored last pass. On the row's
/// first appearance it follows the baseline the last control of `size` stored, and a control whose baseline differs
/// from that asks for one discard pass; where none is stored the tops align and the missing entry asks for one.
pub fn place_label(ui: &Ui, id: Id, size: ControlSize, column: &LabelColumn, flow: Flow, label: Vec2, label_baseline: f32) -> LabelPlacement {
    let control_baseline = control_baseline(ui.ctx(), id, size, label, label_baseline);
    column.place(flow, label, label_baseline, control_baseline)
}

/// Stores the distance from the top of the control of `size` of the row `id` to its first baseline, for the next
/// pass's `place_label`, and for the first appearance of later rows with a control of `size`.
pub fn record_control_baseline(ui: &Ui, id: Id, size: ControlSize, baseline: f32) {
    record_baseline(ui.ctx(), id, Some(size), baseline);
}

/// `record_control_baseline` for the control of the row `id`; `size`: the control's size, when the row's label step
/// knows it.
pub(crate) fn record_baseline(ctx: &egui::Context, id: Id, size: Option<ControlSize>, baseline: f32) {
    layout_memory::record(ctx, sub(id, "baseline"), Vec2::new(0.0, baseline));
    if let Some(size) = size {
        layout_memory::note_typical(ctx, baseline_kind(size), Vec2::new(0.0, baseline));
    }
}

/// The first baseline of the control of `size` of the row `id`, from its top, as `record_control_baseline` stored it
/// last pass. A control that paints no text stored its center line instead; the label's baseline then sits where its
/// text is centered on that line. A row that stored neither (on its first appearance) takes the baseline the last
/// control of `size` stored before this pass, and its own baseline is compared with that one when it records.
pub fn control_baseline(ctx: &egui::Context, id: Id, size: ControlSize, label: Vec2, label_baseline: f32) -> Option<f32> {
    let own = layout_memory::read(ctx, sub(id, "baseline"))
        .map(|size| size.y)
        .or_else(|| layout_memory::read(ctx, sub(id, "centre")).map(|size| size.y + label_baseline - label.y / 2.0));
    own.or_else(|| {
        let typical = layout_memory::typical(ctx, baseline_kind(size))?;
        layout_memory::assume(ctx, sub(id, "baseline"), typical);
        Some(typical.y)
    })
}

/// The key the baselines of the controls of `size` are noted under.
fn baseline_kind(size: ControlSize) -> Id {
    crate::runtime::memory::unique(("label control baseline", size))
}
