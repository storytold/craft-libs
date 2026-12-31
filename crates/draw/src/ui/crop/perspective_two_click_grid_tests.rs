use craft_ui::testing::trial;
use egui::{Rect, pos2};

use super::*;

fn view() -> CanvasView {
    CanvasView::new(Rect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 600.0)), Point::new(400.0, 300.0), 1.0)
}

#[trial]
fn the_two_click_grid_converges_on_the_moving_pointer() {
    let view = view();
    let a = Point::new(100.0, 50.0);
    let b = Point::new(700.0, 80.0);
    let step = 96.0;
    for pointer in [Point::new(530.0, 370.0), Point::new(500.0, 470.0)] {
        let quad = [a, b, pointer, pointer];
        let [a, b, tip, _] = quad.map(|p| view.to_screen(p));
        let lines = preview_grid_lines(&view, &quad, true, true, step);
        assert!(!lines.is_empty());
        let steps = grid_steps(a.distance(b).max(b.distance(tip)).max(tip.distance(a)), step);
        assert_eq!(lines.len(), 2 * (steps - 1));
        for (i, lines) in lines.as_chunks::<2>().0.iter().enumerate() {
            let t = (i + 1) as f32 / steps as f32;
            assert!(lines[0][0].distance(a + (b - a) * t) < 0.001);
            assert_eq!(lines[0][1], tip);
            assert!(lines[1][0].distance(a + (tip - a) * t) < 0.001);
            assert!(lines[1][1].distance(b + (tip - b) * t) < 0.001);
        }
        assert!(preview_grid_lines(&view, &quad, true, false, step).is_empty(), "Show Grid off keeps only the outline");
    }
}

#[trial]
fn a_flat_triangle_has_no_grid_and_the_four_sided_grid_is_unchanged() {
    let view = view();
    let a = Point::new(100.0, 50.0);
    let b = Point::new(700.0, 50.0);
    let flat = Point::new(400.0, 50.0);
    assert!(preview_grid_lines(&view, &[a, b, flat, flat], true, true, 96.0).is_empty());

    let quad = [a, b, Point::new(530.0, 370.0), Point::new(190.0, 340.0)];
    let existing = grid_lines(&view, &quad, 96.0);
    assert!(!existing.is_empty());
    assert_eq!(preview_grid_lines(&view, &quad, false, true, 96.0), existing);
}
