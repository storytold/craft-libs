//! The Scrubby Zoom rate: about one doubling per 50 points past the scrub's start (photocraft#17966).

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, ZoomScheme};
use egui::{Pos2, Rect, Vec2};

use craft_ui::canvas::ZoomDrag;
use craft_ui::testing::trial;

const SCHEME: ZoomScheme = ZoomScheme::PHOTOSHOP;
const SIZE: Size = Size::new(800.0, 600.0);
const ANCHOR: Pos2 = Pos2::new(209.0, 173.0);

fn view(zoom: f64) -> CanvasView {
    CanvasView::new(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)), Point::new(400.0, 300.0), zoom)
}

/// The zoom factor a scrub from `zoom` to `by` points from the press ends at, and whether the press point stayed.
fn scrub(zoom: f64, by: Vec2) -> (f64, bool) {
    let mut view = view(zoom);
    let doc = view.to_doc(ANCHOR);
    let mut drag = ZoomDrag::begin(&view, ANCHOR, true, 1.0);
    for step in 1..=20 {
        drag.drag(&mut view, ANCHOR + by * (step as f32 / 20.0), SIZE, 1.0, &SCHEME);
    }
    (view.zoom / zoom, view.to_doc(ANCHOR).distance(doc) < 1e-9)
}

#[trial]
fn a_scrub_from_one_hundred_percent_ends_within_the_reference_bands() {
    // The reference application's measured ends, as bands: +100 pt about 325 %, +50 pt about 169 %, -100 pt about 31 %.
    for (dx, band) in [(100.0, 3.0..3.5), (50.0, 1.5..1.9), (-100.0, 0.27..0.35)] {
        let (factor, pinned) = scrub(1.0, Vec2::new(dx, 0.0));
        assert!(band.contains(&factor), "a {dx} point scrub from 100 % ends at {factor}");
        assert!(pinned, "a {dx} point scrub keeps the press point");
    }
    // The moves before the start zoom nothing, so a scrub lags the plain rate by the start move's offset.
    let (long, _) = scrub(1.0, Vec2::new(100.0, 0.0));
    assert!(long < 2f64.powf(100.0 / f64::from(ZoomDrag::DOUBLING)), "a 100 point scrub lags the plain rate: {long}");
}

#[trial]
fn the_rate_is_multiplicative_and_only_horizontal_movement_counts() {
    for dx in [100.0, -60.0] {
        let (from_hundred, _) = scrub(1.0, Vec2::new(dx, 0.0));
        let (from_four_hundred, pinned) = scrub(4.0, Vec2::new(dx, 0.0));
        assert!((from_four_hundred / from_hundred - 1.0).abs() < 1e-9, "{dx} points zoom by the same factor from any zoom");
        assert!(pinned);
        let (diagonal, _) = scrub(1.0, Vec2::new(dx, 70.0));
        assert!((diagonal / from_hundred - 1.0).abs() < 1e-9, "a diagonal scrub counts only its horizontal part");
    }
    let (vertical, _) = scrub(1.0, Vec2::new(0.0, 100.0));
    assert_eq!(vertical, 1.0, "a vertical scrub leaves the zoom");
}
