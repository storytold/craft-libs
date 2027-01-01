//! A dialog resized in an embedded shell, whose region keeps it inside.

use craft_ui::contract::{Bind, Role, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::runtime::env::WindowKey;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::shell::AppShell;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, UiBuilder, Vec2};

/// The part of the window the embedded shell fills.
const REGION: Rect = Rect { min: Pos2::new(200.0, 100.0), max: Pos2::new(1000.0, 700.0) };
const SLACK: f32 = 1.5;

/// An embedded shell in [`REGION`] of a larger window, with a dialog open in it.
fn shown() -> Fixture {
    let mut fixture = Fixture::new(|ui| {
        ui.scope_builder(UiBuilder::new().max_rect(REGION), |ui| {
            AppShell::embedded(WindowKey::new("dialog-region"))
                .body(|ui, _, _| {
                    let mut open = true;
                    Dialog::new("Watermark").opened(Bind::bound(&mut open)).buttons([FooterButton::new("OK", DialogRole::Accept)]).show(
                        ui,
                        |ui, _| {
                            ui.allocate_exact_size(Vec2::new(200.0, 100.0), egui::Sense::hover());
                        },
                    );
                })
                .show(ui, &mut ());
        });
    });
    fixture.room(Vec2::new(1600.0, 1000.0)).settle();
    fixture
}

fn dialog(fixture: &Fixture) -> Rect {
    fixture.by_role(Role::DIALOG).first().expect("the dialog shows").rect
}

/// A drag of the dialog's corner far past the region leaves the dialog inside it.
#[trial]
fn in_an_embedded_shell_a_dragged_dialog_stays_in_the_region() {
    let mut fixture = shown();
    let before = dialog(&fixture);
    fixture.drag_at(before.right_bottom() - Vec2::splat(2.0), Vec2::new(550.0, 280.0)).settle();
    let after = dialog(&fixture);
    assert!(after.width() > before.width() && after.height() > before.height(), "the dialog grew: {before:?} to {after:?}");
    assert!(REGION.expand(SLACK).contains_rect(after), "the dialog stays inside {REGION:?}: {after:?}");
}
