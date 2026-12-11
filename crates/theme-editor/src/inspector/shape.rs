//! The view of a shape field: the field's control with the value in force, the changed mark and ↺, the density presets
//! it falls back to (the row's help line), and the value of the theme it is based on.

use super::{Editing, InspectorOutput};
use crate::basics::{BasicsOutput, Form, field_words};
use crate::selection::ShapeKey;
use crate::subject::ModeExplained;
use craft_ui::contract::{Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Shade, Text};
use craft_ui::sections::Section;
use egui::Ui;
use std::sync::Arc;

pub(super) fn shape_view(ui: &mut Ui, key: ShapeKey, modes: &[Arc<ModeExplained>], editing: Option<&Editing<'_>>, out: &mut InspectorOutput) {
    let (Some(editing), Some(first)) = (editing, modes.first()) else { return };
    let app = editing.scope.app.as_ref();
    let form = Form {
        theme: editing.theme,
        explained: &first.explained,
        mode: first.mode,
        size: editing.size,
        refused: editing.refused,
        saved: Some(editing.saved),
        link: editing.link,
        slot: editing.scope.slot(),
        selected: None,
        editable: editing.read_only.is_none(),
        app_scope: editing.scope.app.is_some(),
        place: "inspector",
    };
    let mut made = BasicsOutput::default();
    Section::fixed("Value").show(ui, |ui, _| form.shape_field(ui, &mut made, app, key));
    // The row selects its own field when edited; the view already shows it.
    out.edits.extend(made.edits);
    Section::fixed("Base").show(ui, |ui, _| match editing.base {
        Some(base) => {
            Text::new(field_words(base, app, key)).tooltip("The value the theme this one is based on sets").show(ui);
        }
        None => {
            Text::new("\u{2014}").shade(Shade::Muted).tooltip("The theme has no base").show(ui);
        }
    });
    Section::fixed("Used by").show(ui, |ui, _| {
        Text::new("\u{2014}").shade(Shade::Muted).tooltip("Which parts use this field is not recorded yet").show(ui);
    });
}
