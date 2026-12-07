//! Scrubby Zoom reversals at the document zoom limits.

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, ZoomScheme};
use egui::{Pos2, Rect, Vec2};

use craft_ui::canvas::ZoomDrag;
use craft_ui::testing::trial;

const SCHEME: ZoomScheme = ZoomScheme::PHOTOSHOP;
const SIZE: Size = Size::new(800.0, 600.0);
const ANCHOR: Pos2 = Pos2::new(209.0, 173.0);

fn view() -> CanvasView {
    CanvasView::new(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)), Point::new(400.0, 300.0), 1.0)
}

/// A scrub pressed at the anchor and started by a vertical move, so later moves count from the press's x.
fn begin(view: &mut CanvasView) -> ZoomDrag {
    let mut drag = ZoomDrag::begin(view, ANCHOR, true, 1.0);
    drag.drag(view, ANCHOR + Vec2::new(0.0, ZoomDrag::START), SIZE, 1.0, &SCHEME);
    drag
}

fn scrub(drag: &mut ZoomDrag, view: &mut CanvasView, rates: f32) {
    drag.drag(view, ANCHOR + Vec2::new(rates * ZoomDrag::DOUBLING, 0.0), SIZE, 1.0, &SCHEME);
}

#[trial]
fn reversing_after_the_maximum_starts_from_the_last_clamped_position() {
    let mut view = view();
    let original_doc_point = view.to_doc(ANCHOR);
    let mut drag = begin(&mut view);
    for step in 1..=40 {
        scrub(&mut drag, &mut view, step as f32 / 5.0);
    }
    assert_eq!(view.zoom, SCHEME.max_device());
    scrub(&mut drag, &mut view, 7.0);
    assert_eq!(view.zoom, SCHEME.max_device() / 2.0);
    scrub(&mut drag, &mut view, 6.0);
    assert_eq!(view.zoom, SCHEME.max_device() / 4.0);
    assert!(view.to_doc(ANCHOR).distance(original_doc_point) < 1e-9);
}

#[trial]
fn reversing_after_the_minimum_counts_from_the_minimum() {
    let mut view = view();
    let original_doc_point = view.to_doc(ANCHOR);
    let mut drag = begin(&mut view);
    scrub(&mut drag, &mut view, -10.0);
    assert_eq!(view.zoom, SCHEME.min(SIZE));
    scrub(&mut drag, &mut view, -8.0);
    assert_eq!(view.zoom, SCHEME.min(SIZE) * 4.0);
    assert!(view.to_doc(ANCHOR).distance(original_doc_point) < 1e-9);
}

#[trial]
fn moves_inside_the_range_still_count_from_the_original_press() {
    let mut view = view();
    let mut drag = begin(&mut view);
    for rates in [-6.0, -4.0, 3.0, 0.0] {
        scrub(&mut drag, &mut view, rates);
        assert_eq!(view.zoom, ZoomDrag::scrub_zoom(1.0, rates * ZoomDrag::DOUBLING, SIZE, &SCHEME));
    }
}

#[trial]
fn another_clamp_in_the_same_drag_uses_the_baseline_it_already_holds() {
    let mut view = view();
    let mut drag = begin(&mut view);
    for (rates, want) in [(8.0, 128.0), (7.0, 64.0), (10.0, 128.0), (9.0, 128.0), (7.0, 64.0)] {
        scrub(&mut drag, &mut view, rates);
        assert_eq!(view.zoom, want);
    }
}

#[trial]
fn jumping_straight_to_the_opposite_limit_keeps_the_first_baseline() {
    let min = SCHEME.min(SIZE);
    let max = SCHEME.max_device();
    for steps in [[(8.0, max), (-10.0, min), (-8.0, min)], [(-10.0, min), (10.0, max), (8.0, max)]] {
        let mut view = view();
        let mut drag = begin(&mut view);
        for (rates, want) in steps {
            scrub(&mut drag, &mut view, rates);
            assert_eq!(view.zoom, want, "at {rates} rate lengths from the press");
        }
    }
}
