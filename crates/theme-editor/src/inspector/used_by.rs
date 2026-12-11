//! The Used by section of the role and seed views: how many places of the shown scene take the selection's colours,
//! and for a role one row per component slot and state, each a link that outlines only its places.

use super::{Editing, InspectorOutput};
use crate::uses::{ShowUses, UseGroup, UsedBy};
use craft_ui::buttons::Link;
use craft_ui::contract::{Gap, MemoProps, MemoView, Outbox, Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::Row;
use craft_ui::sections::Section;
use egui::Ui;

/// What the section shows.
#[derive(MemoProps)]
struct UsedByView<'a> {
    uses: UsedBy,
    /// The row a click chose.
    chosen: Outbox<'a, UseGroup>,
}

/// The Used by section over what `editing` carries. It runs again only when that changes; a click on a row asks the
/// preview to outline that row's places.
pub(super) fn used_by(ui: &mut Ui, editing: Option<&Editing<'_>>, out: &mut InspectorOutput) {
    let Some(editing) = editing else { return };
    let mut chosen = Vec::new();
    let props = UsedByView { uses: editing.uses.cloned().unwrap_or_default(), chosen: Outbox::new(&mut chosen) };
    MemoView::new("craft-theme-editor.inspector.used-by", props, used_by_view).show(ui);
    if let Some(group) = chosen.pop() {
        out.show_uses = Some(ShowUses::Group(group));
    }
}

fn used_by_view(props: &mut UsedByView<'_>, ui: &mut Ui) {
    let UsedByView { uses, chosen } = props;
    Section::fixed("Used by").show(ui, |ui, _| {
        if uses.summary.places == 0 {
            Text::new("—").shade(Shade::Muted).tooltip("No place in the shown scene").show(ui);
        } else {
            Text::new(uses.summary.line()).tooltip("Places in the shown scene · slots that take it in how many components").show(ui);
        }
        for (group, places) in &uses.groups {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                let label = group.label();
                if clicked(&Link::new(label.clone()).id_salt(("used-by", label)).tooltip("Outline only these places").show(ui)) {
                    chosen.send(group.clone());
                }
                Text::new(places.to_string()).shade(Shade::Muted).show(ui);
            });
        }
        if !uses.also.is_empty() {
            Text::new(format!("also on {}", uses.also.join(" \u{b7} ")))
                .shade(Shade::Muted)
                .tooltip("States nothing in the shown scene is drawn in now: not outlined")
                .show(ui);
        }
    });
}
