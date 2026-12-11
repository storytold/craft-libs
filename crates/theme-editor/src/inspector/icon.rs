//! The view of an icon: its samples in each mode and ink, its mark, and Replace… (also a drop target) and ↺.

use super::{Editing, IconsContext, InspectorOutput};
use crate::icon_sheet::sample_row;
use crate::icons::{IconsAction, change, icon_of, is_svg, mark};
use crate::session::SessionEdit;
use craft_behavior::{IconId, keyed};
use craft_theme::Mode;
use craft_ui::buttons::{Button, IconButton};
use craft_ui::contract::{Gap, OsFiles, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing, ThemeScope, clicked};
use craft_ui::display::{Icon, Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::List;
use craft_ui::primitives::is_directional;
use craft_ui::sections::{DropAction, Section};
use egui::Ui;
use std::borrow::Cow;

/// The scope the icon draws in under `mode`: the draft theme with its packs.
fn scope(ctx: &IconsContext<'_>, mode: Mode) -> ThemeScope {
    ThemeScope::new().theme(ctx.theme.clone()).icon_packs(ctx.packs.clone()).mode(mode)
}

/// The icon called `name`: samples, mark, Replace… and ↺.
pub(super) fn icon_view(ui: &mut Ui, name: &str, editing: Option<&Editing<'_>>, out: &mut InspectorOutput) {
    let Some((editing, ctx)) = editing.and_then(|editing| editing.icons.map(|ctx| (editing, ctx))) else { return };
    let takes = ctx.pack.is_some() && editing.read_only.is_none();
    Section::fixed("Samples").show(ui, |ui, _| {
        let directional = is_directional(&IconId::from(Cow::Owned(name.to_owned())));
        let lines: Vec<bool> = if directional { vec![false, true] } else { vec![false] };
        let keys: Vec<u64> = (0..lines.len() as u64).collect();
        let source = keyed(&keys, |at: &u64| *at);
        for mode in [Mode::Light, Mode::Dark] {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                crate::code::Mark::of_mode(mode).show(ui);
                Stack::new().fill_width().theme(scope(ctx, mode)).show(ui, |ui, _| {
                    let _ = List::<u64>::new(format!("Icon samples {mode:?}"))
                        .select(SelectMode::None)
                        .natural_height(true)
                        .sizing(Sizing::Content)
                        .show_items(ui, &source, &mut |key, _| sample_row(name.to_owned(), lines[*key as usize], None));
                });
            });
        }
    });
    Section::fixed("Icon").show(ui, |ui, _| {
        let slot = DropAction::<OsFiles>::new(|files: &OsFiles| files.files.iter().any(is_svg)).enabled(takes).show(ui, |ui, _| {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Stack::new().theme(scope(ctx, Mode::Light)).show(ui, |ui, _| {
                    craft_ui::display::Icon::new(icon_of(name)).show(ui);
                });
                Text::new(mark(ctx.theme.icon_pack.as_ref(), &ctx.packs, name).unwrap_or("—")).shade(Shade::Muted).show(ui);
                if Button::new("Replace…").enabled(takes).show(ui).clicks > 0 {
                    out.icons.push(IconsAction::Pick(name.to_owned()));
                }
                let revert = change(ctx.pack, ctx.pack_saved, name);
                if clicked(&IconButton::new(IconId::new("undo")).label("Revert icon").tooltip("Revert").enabled(takes && revert.is_some()).show(ui))
                    && let Some(revert) = revert
                {
                    out.edits.push(SessionEdit::pack(revert.revert(), "Revert icon"));
                }
            });
        });
        if let Some(file) = slot.output.dropped.and_then(|files| files.files.into_iter().find(is_svg)) {
            out.icons.push(IconsAction::Dropped(name.to_owned(), file));
        }
        if let Some(refusal) = ctx.icon_refusal.filter(|refusal| refusal.icon.as_deref() == Some(name)) {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Icon::new(IconId::new("ban").into()).show(ui);
                Text::new(refusal.reason.to_string()).shade(Shade::Muted).show(ui);
            });
        }
    });
}
