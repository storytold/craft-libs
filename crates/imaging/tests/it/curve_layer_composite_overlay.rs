//! The composite curve behind a colour channel's curve in the Properties panel (storytold/photocraft#28110).

use craft_imaging::ui::adjust::{AdjustContext, CurvesPanel, ToneChannels, ToneCurves, ToneSpace};
use craft_imaging::ui::curve::Curve;
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, trial};
use egui::epaint::ColorMode;
use egui::{Color32, Pos2, Shape, vec2};

/// Wider than any icon's strokes, narrower than the graph.
const CURVE_WIDTH: f32 = 100.0;

type Line = (Color32, Vec<Pos2>);

fn lines(shape: Shape, out: &mut Vec<Line>) {
    match shape {
        Shape::Vec(shapes) => shapes.into_iter().for_each(|shape| lines(shape, out)),
        Shape::Path(path) if !path.closed && path.points.len() > 16 && path.visual_bounding_rect().width() > CURVE_WIDTH => {
            if let ColorMode::Solid(color) = path.stroke.color {
                out.push((color, path.points));
            }
        }
        _ => {}
    }
}

/// The curve lines of the panel in `context` showing the channel at `shown`, back to front, with the composite
/// curve through `composite` and bent red and green curves.
fn painted(context: AdjustContext, shown: usize, composite: [f32; 2]) -> Vec<Line> {
    let mut fixture = Fixture::new(move |ui| {
        let channels = ToneChannels::of(ToneSpace::Rgb, false);
        let mut value = ToneCurves::identity(&channels);
        for (curve, middle) in value.curves.iter_mut().zip([composite, [128.0, 90.0], [128.0, 180.0]]) {
            *curve = Curve::smooth(vec![[0.0, 0.0], middle, [255.0, 255.0]]);
        }
        let mut channel = shown;
        CurvesPanel::new("Curves", Bind::bound(&mut value), channels).channel(Bind::bound(&mut channel)).context(context).show(ui);
    });
    fixture.room(vec2(400.0, 1000.0)).settle().record_paint();
    fixture.frame(Vec::new());
    let mut out = Vec::new();
    for clipped in fixture.take_paint().map(|paint| paint.shapes).unwrap_or_default() {
        lines(clipped.shape, &mut out);
    }
    out
}

#[trial]
fn a_properties_channel_view_draws_the_changed_composite_curve_behind_its_own() {
    let bent = painted(AdjustContext::properties(true), 1, [96.0, 140.0]);
    assert_eq!(bent.len(), 2, "the composite curve and the red one, no other channel's");
    assert_ne!(bent[0].0, bent[1].0, "the composite line is not in the channel's ink");
    let [r, g, b, _] = bent[0].0.to_array();
    // Theme grays carry a slight tint, so the three components are close rather than equal.
    assert!(r.max(g).max(b) - r.min(g).min(b) <= 12, "the composite line is a neutral gray: {:?}", bent[0].0);

    let moved = painted(AdjustContext::properties(true), 1, [160.0, 100.0]);
    assert_eq!(moved.len(), 2);
    assert_ne!(bent[0].1, moved[0].1, "the line follows the composite curve");
    assert_eq!(bent[1].1, moved[1].1, "the red curve stays");

    let straight = painted(AdjustContext::properties(true), 1, [128.0, 128.0]);
    assert_eq!(straight.len(), 1, "a straight composite curve adds no line");
}

#[trial]
fn a_dialog_channel_view_draws_no_composite_curve() {
    assert_eq!(painted(AdjustContext::dialog(true), 1, [96.0, 140.0]).len(), 1);
}
