//! The view of an app's icon: the slot on the places an OS shows it, Replace… (also a drop target), Remove for a
//! small size, and ↺.

use super::{Editing, InspectorOutput};
use crate::app_icon_sheet;
use crate::app_icons::{AppIconsAction, draft_scope};
use crate::selection::IconSlot;
use crate::session::SessionEdit;
use craft_behavior::IconId;
use craft_theme::AppId;
use craft_theme::app_icons::AppIconsEdit;
use craft_ui::buttons::{Button, IconButton};
use craft_ui::contract::{Gap, OsFile, OsFiles, Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{Icon, Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::sections::{DropAction, Section};
use egui::Ui;

/// Whether `file` is an SVG or PNG file, by its name or, while the OS tells only a hovered file's type, by its media
/// type.
pub(crate) fn is_drawing(file: &OsFile) -> bool {
    let name = file.name.to_ascii_lowercase();
    name.ends_with(".svg") || name.ends_with(".png") || file.mime == "image/svg+xml" || file.mime == "image/png"
}

/// The icon of `app` at `slot`: the mock of its places, Replace…, Remove and ↺.
pub(super) fn app_icon_view(ui: &mut Ui, app: &AppId, slot: IconSlot, editing: Option<&Editing<'_>>, out: &mut InspectorOutput) {
    let Some((editing, ctx)) = editing.and_then(|editing| editing.icons.map(|ctx| (editing, ctx))) else { return };
    let Some(row) = ctx.apps.iter().find(|row| row.id == *app) else { return };
    let entry = ctx.set.and_then(|set| set.apps.get(app));
    let takes = ctx.set.is_some() && editing.read_only.is_none();
    Section::fixed("Places").show(ui, |ui, _| {
        Stack::new().fill_width().theme(draft_scope(&ctx.theme, &ctx.sets)).show(ui, |ui, _| app_icon_sheet::app(ui, row));
    });
    Section::fixed("Icon").show(ui, |ui, _| {
        let present = entry.is_some();
        let target =
            DropAction::<OsFiles>::new(|files: &OsFiles| files.files.iter().any(is_drawing)).enabled(takes && (present || slot == IconSlot::Source));
        let shown = target.show(ui, |ui, _| {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                let label = match slot {
                    IconSlot::Source => "Replace…".to_owned(),
                    IconSlot::Small(size) => format!("Replace {} px…", size.px()),
                };
                if Button::new(label).enabled(takes && (present || slot == IconSlot::Source)).show(ui).clicks > 0 {
                    out.app_icons.push(match slot {
                        IconSlot::Source => AppIconsAction::PickMaster(app.clone()),
                        IconSlot::Small(size) => AppIconsAction::PickSmall(app.clone(), size),
                    });
                }
                if let IconSlot::Small(size) = slot
                    && entry.is_some_and(|icon| icon.sizes.contains_key(&size))
                    && Button::new("Remove").enabled(takes).show(ui).clicks > 0
                {
                    out.edits.push(SessionEdit::app_icons(AppIconsEdit::RemoveSmall { app: app.clone(), size }, "Remove small drawing"));
                }
                let saved = ctx.set_saved.and_then(|saved| saved.apps.get(app));
                let revert = match (entry, saved) {
                    (Some(draft), Some(saved)) if draft != saved => Some(AppIconsEdit::SetApp { app: app.clone(), icon: saved.clone() }),
                    (Some(_), None) => Some(AppIconsEdit::RemoveApp { app: app.clone() }),
                    (None, Some(saved)) => Some(AppIconsEdit::SetApp { app: app.clone(), icon: saved.clone() }),
                    _ => None,
                };
                if clicked(
                    &IconButton::new(IconId::new("undo")).label("Revert app icon").tooltip("Revert").enabled(takes && revert.is_some()).show(ui),
                ) && let Some(revert) = revert
                {
                    out.edits.push(SessionEdit::app_icons(revert, "Revert app icon"));
                }
            });
        });
        if let Some(file) = shown.output.dropped.and_then(|files| files.files.into_iter().find(is_drawing)) {
            out.app_icons.push(match slot {
                IconSlot::Source => AppIconsAction::DroppedMaster(app.clone(), file),
                IconSlot::Small(size) => AppIconsAction::DroppedSmall(app.clone(), size, file),
            });
        }
        if let Some(refusal) = ctx.app_icon_refusal.filter(|refusal| refusal.app.as_ref() == Some(app)) {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Icon::new(IconId::new("ban").into()).show(ui);
                Text::new(refusal.reason.to_string()).shade(Shade::Muted).show(ui);
            });
        }
    });
}
