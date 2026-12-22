//! The fractional brush diameter of an Alt + right-drag resize (photocraft#16793): with the opt-in
//! [`fractional`](craft_ui::canvas_controls::brush::BrushResizeOptions::fractional) the diameter a resize computes at a
//! zoom other than 100 % keeps its fraction instead of rounding to whole document pixels. The default keeps today's
//! rounding for every host that did not ask, and the readout and the level keep today's look either way.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
use craft_keymap::Mods;
use craft_ui::canvas_controls::CanvasControlWords;
use craft_ui::canvas_controls::brush::{BrushDimensions, BrushResize, BrushResizeOptions, ResizeAxes};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::testing::{Frames, trial};
use egui::{Pos2, Rect, Vec2};

/// The largest diameter the resize accepts: far above every number these trials drag to.
const MAX: f64 = 20_000.0;

/// A view `zoom` screen points per document unit, showing the document point (200, 200) at the centre of a 400 x 400 room.
fn view(zoom: f64) -> CanvasView {
    CanvasView::new(Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0)), Point::new(200.0, 200.0), zoom)
}

/// Where the press lands: the centre of the room, so the anchor is the view's centre.
const PRESS: Pos2 = Pos2::new(200.0, 200.0);

/// The options of a host that asked for fractional diameters, and the plain options of one that did not.
const FRACTIONAL: bool = true;
const DEFAULT: bool = false;

/// Start a resize of a `start` px brush at `zoom`, with the fraction `fractional` asked for, begun at [`PRESS`].
fn begun(zoom: f64, start: f64, fractional: bool) -> BrushResize {
    let mut resize = BrushResize::default();
    let options = BrushResizeOptions::new(MAX).fractional(fractional);
    let step = resize.begin(&view(zoom), PRESS, ResizeAxes::DiameterLevel, BrushDimensions::new(start, 0.5), &options);
    assert!(step.is_some(), "a press at the centre of the room starts a resize");
    resize
}

/// The dimensions the resize holds after the pointer moved `drag` screen points right and `down` points down at `zoom`.
fn dragged(zoom: f64, start: f64, drag: f32, down: f32, fractional: bool) -> BrushDimensions {
    let mut resize = begun(zoom, start, fractional);
    resize.track(&view(zoom), Pos2::new(PRESS.x + drag, PRESS.y + down), Mods::NONE).expect("a moved pointer reports an update").dimensions
}

#[trial]
fn a_resize_at_52_percent_zoom_keeps_the_fractional_diameter() {
    // Measured in photocraft#16793: 50 screen points right of a 100 px brush at 52 % is 100 + 2 x 50 / 0.52 px.
    let step = dragged(0.52, 100.0, 50.0, 0.0, FRACTIONAL);
    assert!((step.diameter - 292.307_692).abs() < 0.01, "52 %, +50 px from 100 px: {}", step.diameter);
    assert_ne!(step.diameter, step.diameter.round(), "the diameter is not a whole number of document pixels");
}

#[trial]
fn a_resize_at_other_zooms_keeps_the_fraction_it_computes() {
    for zoom in [0.52_f64, 0.75, 1.5, 3.0] {
        let from = 100.0;
        let step = dragged(zoom, from, 50.0, 0.0, FRACTIONAL);
        let want = from + 2.0 * 50.0_f64 / zoom;
        assert!((step.diameter - want).abs() < 1e-6, "{zoom}x: {} should be {want}", step.diameter);
    }
    // A start that is already fractional carries on: the resize does not snap the start either.
    let step = dragged(0.52, 100.5, 50.0, 0.0, FRACTIONAL);
    assert!((step.diameter - 292.807_692).abs() < 0.01, "52 %, +50 px from 100.5 px: {}", step.diameter);
}

#[trial]
fn the_release_of_a_resize_commits_the_same_fractional_diameter() {
    let mut resize = begun(0.52, 100.0, FRACTIONAL);
    let at = Pos2::new(PRESS.x + 50.0, PRESS.y);
    let step = resize.finish(&view(0.52), at, Mods::NONE).expect("a release commits");
    assert!((step.dimensions.diameter - 292.307_692).abs() < 0.01, "the release keeps the fraction: {}", step.dimensions.diameter);
    assert!(step.changed, "and the release says the brush changed");
}

#[trial]
fn the_default_still_sets_a_whole_pixel_diameter_at_52_percent_zoom() {
    // The Fill tool's sampling brush, Liquify and Select Mask build their options without asking for a fraction, so
    // they keep today's diameter exactly: the rounded one.
    let step = dragged(0.52, 100.0, 50.0, 0.0, DEFAULT);
    assert_eq!(step.diameter, 292.0, "52 %, +50 px from 100 px stays 292 px as today");
    for zoom in [0.52_f64, 0.75, 1.5, 3.0] {
        let dragged = dragged(zoom, 100.0, 25.0, 0.0, DEFAULT);
        assert_eq!(dragged.diameter, dragged.diameter.round(), "{zoom}x: the default never reports a fraction");
    }
    let small = dragged(0.52, 100.0, -10_000.0, 0.0, DEFAULT);
    let big = dragged(0.52, 100.0, 10_000.0, 0.0, DEFAULT);
    assert_eq!(small.diameter, 1.0, "the default keeps the 1 px minimum");
    assert_eq!(big.diameter, MAX, "the default keeps the app's maximum");
}

#[trial]
fn a_resize_at_100_percent_zoom_stays_a_whole_number_as_today() {
    let step = dragged(1.0, 100.0, 50.0, 0.0, FRACTIONAL);
    assert_eq!(step.diameter, 200.0, "100 %: +50 px from 100 px sets 200 px");
    let turned = dragged(2.0, 100.0, 50.0, 0.0, FRACTIONAL);
    assert_eq!(turned.diameter, 150.0, "200 %: the whole-number case stays whole");
}

#[trial]
fn the_one_pixel_minimum_and_the_maximum_still_clamp_at_a_zoom_other_than_100_percent() {
    let small = dragged(0.52, 100.0, -10_000.0, 0.0, FRACTIONAL);
    assert_eq!(small.diameter, 1.0, "shrinking past a pixel stops at 1 px");
    let big = dragged(0.52, 100.0, 10_000.0, 0.0, FRACTIONAL);
    assert_eq!(big.diameter, MAX, "growing past the app's maximum stops there");
}

#[trial]
fn escape_mid_drag_restores_the_start_diameter_exactly() {
    let mut resize = begun(0.52, 100.5, FRACTIONAL);
    let at = Pos2::new(PRESS.x + 50.0, PRESS.y);
    resize.track(&view(0.52), at, Mods::NONE).expect("a moved pointer reports an update");
    let cancelled = resize.cancel().expect("the resize was still running");
    assert_eq!(cancelled.dimensions.diameter, 100.5, "Escape puts the start size back exactly");
    assert!(!cancelled.changed, "and the run ends as it started");
    assert!(!resize.active(), "the run is over");
}

#[trial]
fn the_readout_still_shows_the_diameter_in_whole_pixels_at_52_percent_zoom() {
    let mut resize = begun(0.52, 100.0, FRACTIONAL);
    let at = Pos2::new(PRESS.x + 50.0, PRESS.y);
    resize.track(&view(0.52), at, Mods::NONE).expect("a moved pointer reports an update");
    let mut rows: Vec<(Label, String)> = Vec::new();
    Frames::new().frame(vec![], |ui| {
        let env = Env::of(ui);
        rows = resize.readout_rows(&env.units(), &env.words::<CanvasControlWords>());
    });
    assert_eq!(rows.len(), 2, "a diameter row and a level row");
    let diameter = &rows[0].1;
    assert!(diameter.contains("292"), "the diameter row shows whole pixels: {diameter}");
    assert!(!diameter.contains("292.") && !diameter.contains("292,"), "no fraction in the readout: {diameter}");
}

#[trial]
fn the_level_still_rounds_to_whole_percents_at_a_zoom_other_than_100_percent() {
    for zoom in [0.52_f64, 1.0, 3.0] {
        for fractional in [FRACTIONAL, DEFAULT] {
            let step = dragged(zoom, 100.0, 0.0, 33.0, fractional);
            let percent = step.level * 100.0;
            assert!((percent - percent.round()).abs() < 1e-9, "{zoom}x, {fractional}: the level stays a whole percent: {}", step.level);
            assert!((percent.round() - 67.0).abs() <= 1.0, "{zoom}x, {fractional}: 33 points down from 50 % lands near 67 %: {percent}");
        }
    }
}

/// The per-movement axis mode (`step_by_axis`, the mode PhotoCraft's Brush tool resizes in) keeps the fraction too
/// when asked, and rounds as today when not.
#[trial]
fn the_per_movement_axis_mode_keeps_the_fraction_when_asked() {
    for (fractional, want) in [(FRACTIONAL, 292.307_692), (DEFAULT, 292.0)] {
        let mut resize = BrushResize::default();
        let options = BrushResizeOptions::new(MAX).fractional(fractional).step_by_axis(true);
        resize
            .begin(&view(0.52), PRESS, ResizeAxes::DiameterLevel, BrushDimensions::new(100.0, 0.5), &options)
            .expect("a press at the centre starts a resize");
        // Two horizontal movements of 25 points each: 50 points right in all.
        resize.track(&view(0.52), Pos2::new(PRESS.x + 25.0, PRESS.y), Mods::NONE).expect("a moved pointer reports an update");
        let step = resize.track(&view(0.52), Pos2::new(PRESS.x + 50.0, PRESS.y), Mods::NONE).expect("a moved pointer reports an update");
        assert!((step.dimensions.diameter - want).abs() < 0.01, "{fractional}: 52 %, +50 px from 100 px: {}", step.dimensions.diameter);
    }
}
