//! Stroke Width…: the properties dialog over the stroke width of the theme's icon pack. A checkbox turns rescaling on
//! and a number sets the width; OK writes the pack edit as one undo step.

use crate::icons::STROKE_WIDTH;
use craft_theme::icon_pack::{IconPackDef, PackEdit};
use craft_ui::patterns::form_dialogs::{DialogFields, HostedPropertiesDialog, Param, ParamKind, PropertiesDialog, PropertiesTab, PropertyRow};

/// The dialog's key, which automation and the dialog host know it by.
pub(crate) const STROKE_KEY: &str = "theme.stroke-width";

const ON: &str = "rescale";
const WIDTH: &str = "width";

/// The values the dialog opens with: the pack's.
fn fields_of(pack: &IconPackDef) -> DialogFields {
    let mut fields = DialogFields::new();
    fields.set(ON, pack.stroke_width.is_some());
    fields.set(WIDTH, f64::from(pack.stroke_width.unwrap_or(STROKE_WIDTH)));
    fields
}

/// The Stroke Width dialog for `pack` on the host's dialog stack.
pub(crate) fn dialog(pack: &IconPackDef) -> HostedPropertiesDialog {
    let rows = vec![
        PropertyRow::field(Param::new(ON, "Rescale strokes", ParamKind::bool(false))),
        PropertyRow::field(Param::new(WIDTH, "Stroke width", ParamKind::number(Some(0.25), Some(8.0), f64::from(STROKE_WIDTH), 0.25, 2))),
    ];
    let tabs = vec![PropertiesTab::new("Icons", rows).key("icons")];
    HostedPropertiesDialog::new(STROKE_KEY, fields_of(pack), move |values| PropertiesDialog::new(STROKE_KEY, "Stroke Width", tabs.clone(), values))
}

/// The edit that makes `pack` hold the dialog's answer `fields`, if that changes it.
pub(crate) fn edit(pack: &IconPackDef, fields: &DialogFields) -> Option<PackEdit> {
    let width = fields.bool(ON).unwrap_or(false).then(|| fields.number(WIDTH).unwrap_or(f64::from(STROKE_WIDTH)) as f32);
    (width != pack.stroke_width).then_some(PackEdit::StrokeWidth(width))
}
