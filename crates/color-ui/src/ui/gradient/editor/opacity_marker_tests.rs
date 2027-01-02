//! The fill of the opacity markers, by default and with `opaque_in_black`.

use craft_theme::Srgba;
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Shape};

use crate::ui::gradient::{ColorStop, GradientEditor, GradientStops, OpacityStop, StopRows, StopRules};

/// The greys of the square opacity markers, left to right, over stops that are opaque, 60 % opaque and clear.
fn marker_greys(opaque_in_black: bool) -> Vec<u8> {
    let mut fixture = Fixture::new(move |ui| {
        let color = |location| ColorStop::new(location, Srgba::from(Color32::RED));
        let mut stops = GradientStops::with_opacity(
            vec![color(0.0), color(1.0)],
            vec![OpacityStop::new(0.0, 1.0), OpacityStop::new(0.5, 0.6), OpacityStop::new(1.0, 0.0)],
        );
        let _ = GradientEditor::new("Gradient", Bind::bound(&mut stops))
            .rules(StopRules::new(StopRows::Split))
            .opaque_in_black(opaque_in_black)
            .fields(false)
            .show(ui);
    });
    fixture.settle();
    let shapes = fixture.frame_shapes();
    (1..=3)
        .filter_map(|i| {
            let hit = fixture.by_label(&format!("Opacity stop {i} of 3")).expect("the opacity marker").rect;
            shapes.iter().find_map(|shape| match shape {
                Shape::Rect(square) if square.fill.a() == 255 && hit.contains(square.rect.center()) => Some(square.fill.r()),
                _ => None,
            })
        })
        .collect()
}

#[trial]
fn an_opacity_marker_fills_darker_as_its_stop_gets_more_opaque_only_when_asked() {
    assert!(matches!(marker_greys(false)[..], [opaque, part, clear] if opaque > part && part > clear), "by default an opaque stop is the lightest");
    assert!(matches!(marker_greys(true)[..], [0, part, 255] if 0 < part && part < 255), "opaque in black runs from black to white");
}
