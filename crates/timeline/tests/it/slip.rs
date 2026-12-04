//! The four-up monitor keeps its geometry when its canvas is short.

use craft_timeline::ui::{SlipFrame, SlipMonitor};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, vec2};

fn monitor(height: f32) -> (Rect, [Rect; 4]) {
    let mut fixture = Fixture::new(|ui| {
        let frame = |name| SlipFrame::new(None, "00:00:00:00", name);
        SlipMonitor::new("Slip monitor", frame("Previous"), frame("In"), frame("Out"), frame("Next")).automation_key("slipMonitor").show(ui);
    });
    fixture.room(vec2(600.0, height)).settle();
    let canvas = fixture.by_label("Slip monitor").expect("monitor").rect;
    let slot = |part: &str| {
        let key = format!("slipMonitor.{part}");
        let node = fixture.tree().keys().into_iter().find(|node| fixture.tree().key_of(*node) == Some(key.as_str())).expect("keyed frame");
        fixture.target(node).expect("frame bounds").rect
    };
    (canvas, [slot("previous"), slot("in"), slot("out"), slot("next")])
}

#[trial]
fn the_slip_four_up_scales_down_on_a_short_canvas_and_neighbours_sit_over_the_outer_corners() {
    let (tall_canvas, tall) = monitor(500.0);
    let (short_canvas, short) = monitor(160.0);
    for (canvas, [previous, inn, out, next]) in [(tall_canvas, tall), (short_canvas, short)] {
        for rect in [previous, inn, out, next] {
            assert!(canvas.contains_rect(rect));
        }
        assert!((inn.right() - out.left()).abs() < 0.01);
        assert!((previous.left() - inn.left()).abs() < 0.01 && (previous.bottom() - inn.top()).abs() < 0.01);
        assert!((next.right() - out.right()).abs() < 0.01 && (next.bottom() - out.top()).abs() < 0.01);
        assert!(((inn.left() + out.right()) / 2.0 - canvas.center().x).abs() < 0.01);
    }
    assert!(short[1].width() < tall[1].width());
}

/// The slip shows as one composite picture: a black plate behind the four frames, across the monitor and clear of the
/// frames above and below, as an editor's slip overlay stands in the monitor's picture.
#[trial]
fn the_slip_frames_stand_on_one_black_plate_taller_than_they_are() {
    let mut fixture = Fixture::new(|ui| {
        let frame = |name| SlipFrame::new(None, "00:00:00:00", name);
        SlipMonitor::new("Slip monitor", frame("Previous"), frame("In"), frame("Out"), frame("Next")).automation_key("slipMonitor").show(ui);
    });
    fixture.room(vec2(600.0, 500.0)).settle();
    let (_, slots) = monitor(500.0);
    let frames = slots.iter().fold(Rect::NOTHING, |all, slot| all.union(*slot));
    let plates: Vec<Rect> = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill == egui::Color32::BLACK => Some(rect.rect),
            _ => None,
        })
        .filter(|plate| plate.contains_rect(frames))
        .collect();
    assert!(plates.iter().any(|plate| plate.height() > frames.height()), "a black plate holds the frames: {plates:?} around {frames:?}");
}
