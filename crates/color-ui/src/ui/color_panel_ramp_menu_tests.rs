use craft_theme::Srgba;
use craft_ui::contract::Bind;
use craft_ui::testing::pointer::{moved, secondary};
use craft_ui::testing::{Fixture, trial};
use egui::vec2;

use super::{ColorPanel, ColorPanelMode, ColorPanelState};

/// The ramp's context menu sets Make Ramp Web Safe apart from the ramps with a separator, so the gap above it is wider
/// than the gap between two ramps (photocraft#27655).
#[trial]
fn the_ramp_menu_draws_a_separator_before_make_ramp_web_safe() {
    let mut state = ColorPanelState { mode: ColorPanelMode::RgbSliders, ..Default::default() };
    let mut fixture = Fixture::new(move |ui| {
        let _ = ColorPanel::new(Bind::bound(&mut state), [Srgba::rgb(1.0, 0.0, 0.0), Srgba::rgb(1.0, 1.0, 1.0)]).show(ui);
    });
    fixture.room(vec2(400.0, 700.0)).settle();
    let at = fixture.by_label("Color Ramp").expect("the ramp").rect.center();
    fixture.frame(vec![moved(at)]).frame(vec![secondary(at, true)]).frame(vec![secondary(at, false)]).settle();

    let row = |label: &str| fixture.by_label(label).expect("a row of the ramp menu").rect;
    let grayscale = row("Grayscale Ramp");
    let current = row("Current Colors");
    let web_safe = row("Make Ramp Web Safe");
    let between_ramps = current.top() - grayscale.bottom();
    let above_web_safe = web_safe.top() - current.bottom();
    assert!(above_web_safe > between_ramps + 0.5, "no separator: {above_web_safe} above Make Ramp Web Safe, {between_ramps} between ramps");
}
