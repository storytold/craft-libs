//! The label column a composite's caption joins (`PaintUi::labelled_in_column`), as the composite's measure reads it.

use super::leaf::{LabelLeaf, colon};
use super::place::{ColumnRow, column_floor, label_gap, label_room, shared_column, with_tolerance};
use super::props::{CaptionColumn, FieldLayout, LabelKind, LabelScheme, SideLabel, UncaptionedRows};
use crate::contract::ColumnLead;
use crate::contract::cx::Under;
use crate::runtime::env::{Env, Label};
use egui::{Id, Ui};

/// The label column a caption beside its control takes (`caption_column`).
#[derive(Clone, Copy)]
pub(crate) struct CaptionWidth {
    /// The column with its lead: the group's shared column, or the lead and the caption's own width, at least the
    /// scheme's floor, where it shares none.
    pub width: f32,
    /// The caption's natural width; 0 for a hidden label, which draws none.
    pub own: f32,
    /// `width` is the group's shared column.
    pub shared: bool,
}

impl CaptionWidth {
    /// A visible caption uses the column only if both the caption and the control fit.
    pub(crate) fn after_lead(self, lead: f32, fits: bool) -> f32 {
        let natural = lead + self.own;
        if fits && self.width + 0.5 >= natural { self.width } else { natural }
    }

    pub(crate) fn measured_after_lead(self, ui: &Ui, env: &Env, side: &SideLabel, lead: ColumnLead, control_min: f32) -> f32 {
        if side.layout != FieldLayout::Beside {
            return self.width.max(lead.lead + self.own);
        }
        let ctx = ui.ctx();
        let fits = label_room(ctx).filter(|_| !env.content.0).is_none_or(|room| {
            let cell = room - lead.outside_cell(room);
            self.width + label_gap(env) + control_min <= with_tolerance(ctx, cell)
        });
        if side.kind == LabelKind::Hidden {
            return if self.shared && fits { self.width } else { lead.lead };
        }
        self.after_lead(lead.lead, fits)
    }
}

/// The label column `text` with `side` takes beside its control with the points of `column_lead` kept free before it, measured in
/// `ui` under `under` as the label step measures the label, beside a control at least `control_min` wide (0 where the
/// caller does not know it): the column of the group around, which the label and its lead report their width to, at
/// least the scheme's floor and capped as every labelled row of the group reads it, or the lead and the label's own
/// width where it shares none (no group, a field's control, an inline form without a shared column). When `column_lead`
/// reports the control's least width, that width in the composite's cell helps cap the whole group's column. A hidden label
/// reports only the lead and reads the column a hidden label's control skips (`place::hidden_control`). A label not
/// beside its control takes the lead and its own width.
pub(crate) fn caption_column(
    ui: &Ui,
    env: &Env,
    id: Id,
    text: &Label,
    side: &SideLabel,
    under: &Under,
    (column_lead, control_min): (ColumnLead, f32),
) -> CaptionWidth {
    let lead = column_lead.lead;
    let hidden = side.kind == LabelKind::Hidden;
    let glyph = matches!(side.kind, LabelKind::Glyph(_));
    // A hidden label draws no caption, so its name widens no column.
    let own = if hidden { 0.0 } else { natural_width(ui, env, id, text, side, under) };
    if side.layout != FieldLayout::Beside {
        return CaptionWidth { width: lead + own, own, shared: false };
    }
    let floor = if hidden { 0.0 } else { column_floor(env, glyph) };
    let alone = CaptionWidth { width: lead + own.max(floor), own, shared: false };
    let scheme = env.values.get::<LabelScheme>();
    let shared = if hidden {
        // As a hidden label's control: under `UncaptionedRows::Start` a form's row without a caption starts at its start.
        !(scheme == LabelScheme::Form && env.values.get::<UncaptionedRows>() == UncaptionedRows::Start)
    } else {
        // As the label step decides a beside label's column: an inline form shares none unless it asks for one.
        scheme != LabelScheme::Inline || env.values.get::<CaptionColumn>().shared()
    };
    if !shared {
        return alone;
    }
    let reported = if hidden { lead } else { (lead + own).max(floor) };
    let column = if glyph {
        crate::layout::ambient_width(ui.ctx(), &crate::layout::GLYPHS, reported)
    } else {
        let row = ColumnRow {
            control_min,
            reports: column_lead.reports,
            bounded: !env.content.0,
            leaf: true,
            cells: column_lead,
            caption: Some(lead + own),
        };
        shared_column(ui.ctx(), label_gap(env), reported, row)
    };
    match column.filter(|width| *width > 0.0) {
        Some(width) => CaptionWidth { width, own, shared: true },
        None => alone,
    }
}

/// The natural width the label `text` with `side` takes beside its control (`CaptionWidth::own`), which no group's
/// column hears of: 0 for a hidden label and for one not beside its control.
pub(crate) fn caption_width(ui: &Ui, env: &Env, id: Id, text: &Label, side: &SideLabel, under: &Under) -> f32 {
    if side.kind == LabelKind::Hidden || side.layout != FieldLayout::Beside {
        return 0.0;
    }
    natural_width(ui, env, id, text, side, under)
}

/// The natural width of the label `text` with `side`, with the colon the label step draws after it (`leaf::colon`).
fn natural_width(ui: &Ui, env: &Env, id: Id, text: &Label, side: &SideLabel, under: &Under) -> f32 {
    let mut leaf = crate::contract::changed(LabelLeaf::new(side.kind.shown(text).clone(), 0.0), env);
    leaf.named = !side.content_only(false);
    leaf.colon = colon(env, side, text).filter(|_| leaf.named);
    match &side.kind {
        LabelKind::Glyph(glyph) => leaf.glyph = Some(glyph.resolved(env.view())),
        _ => {
            leaf.icon = side.icon.clone();
            leaf.detail = side.detail.as_ref().map(|detail| env.view().resolve(detail));
        }
    }
    crate::contract::run::measure_under(&mut leaf, ui, Some(id), craft_behavior::Proposal::Ideal, Some(under)).x
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod tests {
    use super::{CaptionWidth, ColumnLead, Env, LabelKind, SideLabel};
    use crate::layout::ColumnGroup;
    use crate::testing::trial;

    #[trial]
    fn hidden_caption_skips_only_the_lead_when_the_column_does_not_fit() {
        let _ = egui::Context::default().run_ui(egui::RawInput::default(), |ui| {
            let env = Env::of(ui);
            let side = SideLabel::new().kind(LabelKind::Hidden);
            let caption = CaptionWidth { width: 60.0, own: 0.0, shared: true };
            let lead = ColumnLead::new(12.0);
            ColumnGroup::scope_measured(ui, "hidden caption", None, |ui, group| {
                group.offer(200.0);
                assert_eq!(caption.measured_after_lead(ui, &env, &side, lead, 60.0), caption.width);
                let narrow = lead.cells(2, 0.0);
                assert_eq!(caption.measured_after_lead(ui, &env, &side, narrow, 60.0), lead.lead);
            });
        });
    }
}
