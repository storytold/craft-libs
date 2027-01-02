use super::ToggleNames;
use crate::runtime::frame::{PerViewport, Stamped, Stored};
use egui::{Context, Id};

/// Per-pass row records consumed after the detail body, including empty records that suppress fallback cells.
#[derive(Default)]
struct ToggleRows(crate::runtime::egui::memory::FastMap<Id, ToggleNames>);

impl Stored for ToggleRows {}

fn with_toggle_rows<R>(ctx: &Context, f: impl FnOnce(&mut ToggleRows) -> R) -> R {
    let facts = crate::runtime::frame::facts(ctx);
    PerViewport::<Stamped<ToggleRows>>::with_pass(ctx, facts.viewport, facts.pass_nr, |rows, _| rows.0.clear(), f)
}

pub(super) fn record(ctx: &Context, item: Id, names: ToggleNames) {
    with_toggle_rows(ctx, |rows| {
        rows.0.insert(item, names);
    });
}

pub(super) fn take(ctx: &Context, item: Id) -> Option<ToggleNames> {
    with_toggle_rows(ctx, |rows| rows.0.remove(&item))
}
