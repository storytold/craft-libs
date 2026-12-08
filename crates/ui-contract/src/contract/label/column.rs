//! The label column a composite's caption joins (`PaintUi::labelled_in_column`), as the composite's measure reads it.

use super::leaf::{LabelLeaf, colon_of};
use super::props::{CaptionColumn, FieldLayout, LabelKind, LabelScheme, SideLabel};
use crate::contract::cx::Under;
use crate::runtime::env::{Env, Label};
use crate::runtime::words::CommonWords;
use egui::{Id, Ui};

/// The width of the label column `text` with `side` takes beside its control with `lead` points kept free before it,
/// measured in `ui` under `under` as the label step measures the label, and the label's own width: the column of the
/// group around, which the label and its lead report their width to, or the lead and the label's own width where it
/// shares none (no group, a field's control, an inline form without a shared column). A label not beside its control
/// takes the lead and its own width.
pub(crate) fn caption_column(ui: &Ui, env: &Env, id: Id, text: &Label, side: &SideLabel, under: &Under, lead: f32) -> (f32, f32) {
    let mut leaf = LabelLeaf::new(side.kind.shown(text).clone(), 0.0);
    leaf.named = !side.content_only(false);
    match &side.kind {
        LabelKind::Glyph(glyph) => leaf.glyph = Some(glyph.resolved(env.view())),
        kind => {
            // A form's text caption draws a colon after its name, unless the name ends in one (`leaf::colon`).
            let form = env.values.get::<LabelScheme>() == LabelScheme::Form && side.layout == FieldLayout::Beside;
            let name = env.view().resolve(kind.shown(text));
            if form
                && leaf.named
                && matches!(kind, LabelKind::Text | LabelKind::Short(_))
                && !name.as_str().is_empty()
                && !name.as_str().ends_with([':', '\u{ff1a}'])
            {
                leaf.colon = Some(colon_of(&env.words::<CommonWords>()));
            }
            leaf.icon = side.icon.clone();
            leaf.detail = side.detail.as_ref().map(|detail| env.view().resolve(detail));
        }
    }
    let own = crate::contract::run::measure_under(&mut leaf, ui, Some(id), craft_behavior::Proposal::Ideal, Some(under)).x;
    if side.layout != FieldLayout::Beside {
        return (lead + own, own);
    }
    // As the label step decides a beside label's column: an inline form shares none unless it asks for one.
    let key = if leaf.glyph.is_some() { crate::layout::GLYPHS } else { crate::layout::LABELS };
    let shared = env.values.get::<LabelScheme>() != LabelScheme::Inline || env.values.get::<CaptionColumn>().shared();
    let width = crate::layout::ambient_width(ui.ctx(), &key, lead + own).filter(|width| shared && *width > 0.0).unwrap_or(lead + own);
    (width, own)
}
