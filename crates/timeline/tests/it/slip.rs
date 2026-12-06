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

/// The plate is the monitor's picture: a frame's shape, with the four frames centred in it so a band of the plate shows
/// above them and below them alike; the offset bar stands in the room under the plate, as clear of the plate as of the
/// monitor's foot, not pressed to the foot.
#[trial]
fn the_slip_plate_is_a_frame_with_bands_round_the_frames_and_the_offset_stands_under_it() {
    let mut fixture = Fixture::new(|ui| {
        let frame = |name| SlipFrame::new(None, "00:00:00:00", name);
        SlipMonitor::new("Slip monitor", frame("Previous"), frame("In"), frame("Out"), frame("Next"))
            .offset(("+00:00:01:00".into(), 24))
            .automation_key("slipMonitor")
            .show(ui);
    });
    fixture.room(vec2(600.0, 700.0)).settle();
    let monitor = fixture.by_label("Slip monitor").expect("monitor").rect;
    let keyed = |key: &str| {
        let node = fixture.tree().keys().into_iter().find(|node| fixture.tree().key_of(*node) == Some(key)).expect(key);
        fixture.target(node).expect("bounds").rect
    };
    let frames = ["previous", "in", "out", "next"].map(|part| keyed(&format!("slipMonitor.{part}"))).into_iter().fold(Rect::NOTHING, Rect::union);
    let offset = keyed("slipMonitor.offset");
    let plate = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill == egui::Color32::BLACK && rect.rect.contains_rect(frames) => Some(rect.rect),
            _ => None,
        })
        .reduce(|a, b| if a.area() < b.area() { a } else { b })
        .expect("a black plate holds the frames");
    let (above, below) = (frames.top() - plate.top(), plate.bottom() - frames.bottom());
    assert!(above > 0.0 && (above - below).abs() < 1.0, "a band above the frames and a like band below: {above} and {below}");
    assert!((plate.width() / plate.height() - 16.0 / 9.0).abs() < 0.02, "the plate is a frame's shape: {plate:?}");
    assert!(offset.top() >= plate.bottom(), "the offset stands under the plate: {offset:?} under {plate:?}");
    let (over, under) = (offset.top() - plate.bottom(), monitor.bottom() - offset.bottom());
    assert!(
        over > 0.0 && under > 0.0 && (over - under).abs() < over.max(under) / 2.0,
        "the offset stands in the room under the plate, not at the foot: {over} over it, {under} under it"
    );
}

/// The ink each painted run of `text` is drawn in.
fn inks_of(shapes: &[egui::Shape], text: &str) -> Vec<egui::Color32> {
    let mut found = Vec::new();
    let mut stack: Vec<&egui::Shape> = shapes.iter().collect();
    while let Some(shape) = stack.pop() {
        match shape {
            egui::Shape::Text(run) if run.galley.job.text == text => {
                let section = run.galley.job.sections.first().map(|section| section.format.color);
                let ink = run.override_text_color.or(section.filter(|c| *c != egui::Color32::PLACEHOLDER)).unwrap_or(run.fallback_color);
                found.push(ink);
            }
            egui::Shape::Vec(nested) => stack.extend(nested.iter()),
            _ => {}
        }
    }
    found
}

/// The four timecodes stand over their pictures, so they take the over-picture ink, lighter than the panel's text ink
/// the clip's name is in (production's slip overlay writes them white), and the neighbours' match the new In and Out.
#[trial]
fn the_slip_timecodes_over_the_pictures_take_the_over_picture_ink() {
    let mut fixture = Fixture::new(|ui| {
        let frame = |time, name| SlipFrame::new(None, time, name);
        SlipMonitor::new(
            "Slip monitor",
            frame("00:00:01:00", "Before"),
            frame("00:00:02:00", "Clip"),
            frame("00:00:03:00", "Clip"),
            frame("00:00:04:00", "After"),
        )
        .automation_key("slipMonitor")
        .show(ui);
    });
    fixture.room(vec2(600.0, 500.0)).settle();
    let shapes = fixture.frame_shapes();
    let name = inks_of(&shapes, "Clip");
    let name = *name.first().expect("the clip's name is painted");
    let light = |c: egui::Color32| u32::from(c.r()) + u32::from(c.g()) + u32::from(c.b());
    let times: Vec<egui::Color32> =
        ["00:00:01:00", "00:00:02:00", "00:00:03:00", "00:00:04:00"].iter().flat_map(|time| inks_of(&shapes, time)).collect();
    assert_eq!(times.len(), 4, "each timecode is painted once: {times:?}");
    assert!(times.iter().all(|ink| *ink == times[0]), "one ink for the four timecodes: {times:?}");
    assert!(times[0] != name && light(times[0]) > light(name), "the timecodes read lighter than the name's text ink: {times:?} against {name:?}");
}
