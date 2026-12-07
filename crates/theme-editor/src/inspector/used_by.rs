//! The Used by section of the role and seed views: how many places of the shown scene take the selection's colours.

use super::Editing;
use crate::uses::UsesSummary;
use craft_ui::contract::{MemoProps, MemoView, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Shade, Text};
use craft_ui::sections::Section;
use egui::Ui;

/// What the section shows.
#[derive(MemoProps)]
struct UsedBy {
    uses: UsesSummary,
}

/// The Used by section over the counts `editing` carries. It runs again only when the counts change.
pub(super) fn used_by(ui: &mut Ui, editing: Option<&Editing<'_>>) {
    let Some(editing) = editing else { return };
    MemoView::new("craft-theme-editor.inspector.used-by", UsedBy { uses: editing.uses }, used_by_view).show(ui);
}

fn used_by_view(props: &mut UsedBy, ui: &mut Ui) {
    let uses = props.uses;
    Section::fixed("Used by").show(ui, |ui, _| {
        if uses.places == 0 {
            Text::new("—").shade(Shade::Muted).tooltip("No place in the shown scene").show(ui);
        } else {
            Text::new(uses.line()).tooltip("Places in the shown scene · slots that take it in how many components").show(ui);
        }
    });
}
