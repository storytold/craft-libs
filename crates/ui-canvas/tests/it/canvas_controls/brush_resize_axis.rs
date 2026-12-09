//! The Brush HUD's per-movement directions and limit behavior.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
use craft_keymap::Mods;
use craft_ui::canvas_controls::brush::{BrushDimensions, BrushResize, BrushResizeOptions, ResizeAxes};
use craft_ui::testing::trial;
use egui::{Pos2, Rect, pos2, vec2};

const START: Pos2 = pos2(200.0, 200.0);

fn resize(level: f64, step_by_axis: bool) -> (BrushResize, CanvasView) {
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)), Point::new(400.0, 300.0), 1.0);
    let mut resize = BrushResize::default();
    let options = BrushResizeOptions::new(2000.0).travel(400.0).step_by_axis(step_by_axis);
    resize.begin(&view, START, ResizeAxes::DiameterLevel, BrushDimensions::new(13.0, level), &options).expect("begin a brush resize");
    (resize, view)
}

#[trial]
fn each_movement_has_its_own_axis_and_exact_diagonal_boundaries() {
    let (mut brush, view) = resize(0.0, true);
    let mut at = START;
    for _ in 0..10 {
        at += vec2(10.0, 10.0);
        assert!(brush.track(&view, at, Mods::NONE).is_none());
    }
    for _ in 0..10 {
        at += vec2(10.0, 4.0);
        brush.track(&view, at, Mods::NONE);
    }
    assert_eq!(brush.dimensions(), Some(BrushDimensions::new(213.0, 0.0)));

    brush.track(&view, at + vec2(10.0, 5.0), Mods::NONE);
    assert_eq!(brush.dimensions(), Some(BrushDimensions::new(233.0, 0.0)));
    at += vec2(10.0, 5.0);
    assert!(brush.track(&view, at + vec2(4.0, 12.0), Mods::NONE).is_none());
    at += vec2(4.0, 12.0);
    brush.track(&view, at + vec2(3.0, 10.0), Mods::NONE);
    assert_eq!(brush.dimensions(), Some(BrushDimensions::new(233.0, 0.03)));
}

#[trial]
fn vertical_travel_keeps_fractional_steps_and_discards_travel_past_limits() {
    for (initial, direction, expected) in [(0.0, -1.0, 0.25), (1.0, 1.0, 0.75)] {
        let (mut brush, view) = resize(initial, true);
        brush.track(&view, START + vec2(0.0, 100.0 * direction), Mods::NONE);
        let step = brush.finish(&view, START, Mods::NONE).expect("commit the movement back from the limit");
        assert_eq!(step.dimensions, BrushDimensions::new(13.0, expected));
    }

    let (mut brush, view) = resize(0.5, true);
    for dy in 1_u8..=100 {
        brush.track(&view, START - vec2(0.0, f32::from(dy)), Mods::NONE);
    }
    assert_eq!(brush.dimensions(), Some(BrushDimensions::new(13.0, 0.25)));
    let back = brush.finish(&view, START, Mods::NONE).expect("commit the movement back without touching a limit");
    assert_eq!(back.dimensions, BrushDimensions::new(13.0, 0.5));
    assert!(!back.changed);

    let (mut other, view) = resize(0.0, false);
    let both = other.finish(&view, START + vec2(10.0, 10.0), Mods::NONE).expect("default resize still measures both axes from the press");
    assert_eq!(both.dimensions, BrushDimensions::new(33.0, 0.03));
}

#[trial]
fn a_non_finite_offset_counts_as_zero_and_the_finite_one_still_moves() {
    let (mut brush, view) = resize(0.5, true);
    let step = brush.finish(&view, pos2(START.x + 10.0, f32::NAN), Mods::NONE).expect("commit a movement with a non-finite offset");
    assert_eq!(step.dimensions, BrushDimensions::new(33.0, 0.5), "the horizontal travel is kept");

    let (mut brush, view) = resize(0.5, true);
    brush.track(&view, pos2(f32::INFINITY, START.y + 100.0), Mods::NONE);
    brush.track(&view, pos2(START.x, START.y + 100.0), Mods::NONE);
    assert_eq!(brush.dimensions(), Some(BrushDimensions::new(13.0, 0.75)), "the vertical travel is kept, and a finite point after it adds nothing");
}

#[trial]
fn each_offset_is_measured_from_the_reported_point() {
    // 200 - 199.9 is not 0.1 in f32: an offset added back to the previous point would leave it a rounding step off,
    // and the exact 3:1 movement (4, 12) that follows would count as vertical.
    let (mut brush, view) = resize(0.5, true);
    brush.track(&view, pos2(0.1, START.y), Mods::NONE);
    let step = brush.finish(&view, pos2(4.1, START.y + 12.0), Mods::NONE).expect("commit the exact 3:1 movement");
    assert_eq!(step.dimensions.level, 0.5, "exactly 3:1 leaves the level");
}
