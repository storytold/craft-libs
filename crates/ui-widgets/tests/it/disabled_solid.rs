//! `DisabledSolidLook`: a disabled solid button keeps its dimmed tone by default, and under `Neutral` paints as a
//! disabled filled neutral button does.

use craft_theme::Variant;
use craft_theme::variant::{Emphasis, Tone};
use craft_ui::buttons::Button;
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::runtime::env::with_env;
use craft_ui::style::DisabledSolidLook;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Shape};

fn fills(shapes: &[Shape], out: &mut Vec<Color32>) {
    for shape in shapes {
        match shape {
            Shape::Vec(shapes) => fills(shapes, out),
            Shape::Rect(rect) if rect.fill.a() > 0 => out.push(rect.fill),
            _ => {}
        }
    }
}

/// The fills a disabled button of `variant` paints under `look`.
fn disabled_fills(variant: Variant, look: DisabledSolidLook) -> Vec<Color32> {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(look);
            },
            |ui| {
                let _ = Button::new("Add to timeline").variant(variant).enabled(false).show(ui);
            },
        );
    });
    fixture.settle();
    let mut out = Vec::new();
    fills(&fixture.frame_shapes(), &mut out);
    out
}

#[trial]
fn a_neutral_scope_paints_a_disabled_primary_button_as_a_disabled_neutral_one() {
    let neutral = Variant::look(Emphasis::Filled, Tone::Neutral);
    let plain = disabled_fills(neutral, DisabledSolidLook::Dimmed);
    assert!(!plain.is_empty(), "a disabled filled button paints its face");
    assert_ne!(disabled_fills(Variant::PRIMARY, DisabledSolidLook::Dimmed), plain, "by default a disabled primary keeps its tone");
    assert_eq!(disabled_fills(Variant::PRIMARY, DisabledSolidLook::Neutral), plain, "a neutral scope draws it as the plain one");
    assert_eq!(disabled_fills(neutral, DisabledSolidLook::Neutral), plain, "and leaves the plain one as it was");
}
