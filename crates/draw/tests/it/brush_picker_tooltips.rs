//! The Brush Preset picker's tooltips: the angle widget, Size, Hardness and the + button read the reference's text.

use craft_draw::ui::brush_presets::{BrushCardParts, BrushPickerState, BrushPickerValues, BrushPresetPicker, BrushRowPaint, brush_row};
use craft_draw::ui::brush_settings::TipAngle;
use craft_ui::contract::Bind;
use craft_ui::patterns::presets::{PresetFns, PresetRow, PresetSource};
use craft_ui::primitives::FacePaint;
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Vec2};

fn one_row(parts: &BrushCardParts, env: &Env) -> Vec<PresetRow<u32>> {
    let paint = BrushRowPaint::new(FacePaint::new(1, |_, _| {}), FacePaint::new(2, |_, _| {}));
    vec![brush_row(1, "Soft Round", 0, 45.0, *parts, env, &paint)]
}

/// Measured: each control's accessible description is the tooltip it shows.
#[trial]
fn the_pickers_controls_carry_the_reference_tooltips() {
    let mut current = Some(1u32);
    let mut state = BrushPickerState::<u32>::new();
    let mut open = true;
    let mut fixture = Fixture::new(move |ui| {
        let rows = PresetSource::new(state.parts, PresetFns::new(one_row));
        let values = BrushPickerValues::new(12.0, Some(0.5)).with_tip(TipAngle::new(0.0, 1.0));
        let _ = BrushPresetPicker::new("Brush Preset picker", Bind::bound(&mut current), &rows, Bind::bound(&mut state), values)
            .open_at(Pos2::new(160.0, 120.0), Bind::bound(&mut open))
            .show(ui);
    });
    fixture.room(Vec2::new(640.0, 760.0));
    fixture.settle();
    let cases = [
        ("Tip angle and roundness", "Set the brush angle and roundness"),
        ("Size", "Set the diameter for the primary brush and scale the dual brush"),
        ("Hardness", "Set the brush hardness"),
        ("New Brush Preset", "Create a new preset from this brush"),
    ];
    for (label, tip) in cases {
        let node = fixture.by_label(label).unwrap_or_else(|| panic!("the picker shows {label}")).node;
        assert_eq!(fixture.tree().description_of(node), Some(tip), "{label}: the tooltip is the control's description");
    }
}
