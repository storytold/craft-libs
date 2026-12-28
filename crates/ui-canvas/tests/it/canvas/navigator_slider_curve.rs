use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::NavigatorZoomRow;
use craft_ui::contract::Bind;
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::value_drag::Slider;
use egui::{Key, Modifiers, Rect, vec2};
use std::cell::Cell;
use std::rc::Rc;

#[trial]
fn actual_pixels_split_the_navigator_track_for_different_documents() {
    for height in [1000.0, 500.0] {
        let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::ORIGIN, 1.0)));
        let shown = view.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut current = shown.get();
            let _ = NavigatorZoomRow::new(Bind::bound(&mut current), Size::new(1600.0, height)).show(ui);
            shown.set(current);
        });
        fixture.room(vec2(900.0, 100.0)).settle();
        let thumb = |f: &Fixture| {
            let slider = f.by_role(Role::SLIDER)[0];
            pointer::part_rect_of_node(f.ctx(), slider.node.into(), Slider::THUMB).unwrap().center()
        };
        let place = |f: &mut Fixture, zoom| {
            let mut current = view.get();
            current.zoom = zoom;
            view.set(current);
            f.settle();
            thumb(f)
        };
        let left = place(&mut fixture, 2.0 / height);
        let right = place(&mut fixture, 128.0);
        let middle = place(&mut fixture, 1.0);
        assert!((middle.x - (left.x + right.x) * 0.5).abs() < 1.0);
        if height == 1000.0 {
            for (fraction, percent) in [(0.19, 2.35), (0.34, 14.2), (0.5, 100.0), (0.63, 367.0), (0.78, 1564.0), (1.0, 12800.0), (0.0, 0.2)] {
                let from = thumb(&fixture);
                fixture.drag_at(from, left.lerp(right, fraction) - from).settle();
                let applied = view.get().zoom * 100.0;
                assert!((applied / percent - 1.0).abs() < 0.12, "{fraction}: {applied}");
            }
        }
    }
}

#[trial]
fn keys_and_wheel_keep_logarithmic_steps_on_both_sides_of_actual_pixels() {
    for initial in [1.0, 0.25] {
        let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::ORIGIN, initial)));
        let shown = Rc::clone(&view);
        let mut f = Fixture::new(move |ui| {
            let mut current = shown.get();
            let _ = NavigatorZoomRow::new(Bind::bound(&mut current), Size::new(1600.0, 1000.0)).show(ui);
            shown.set(current);
        });
        f.room(vec2(900.0, 100.0)).settle();
        let slider = f.by_role(Role::SLIDER)[0];
        let thumb = pointer::part_rect_of_node(f.ctx(), slider.node.into(), Slider::THUMB).unwrap().center();
        f.click_at(thumb).settle();
        let check = |want: f64| {
            let actual = view.get().zoom;
            assert!((actual / want - 1.0).abs() < 0.0001, "expected {want}, got {actual}");
        };
        let factor = 10.0_f64.powf(0.1);
        f.key(Key::ArrowLeft, Modifiers::NONE).settle();
        check(initial / factor);
        f.key(Key::ArrowRight, Modifiers::NONE).settle();
        check(initial);
        f.frame(vec![pointer::moved(thumb), pointer::wheel(40.0)]).settle();
        check(initial * factor);
        f.frame(vec![pointer::wheel(-40.0)]).settle();
        check(initial);
        f.key(Key::PageUp, Modifiers::NONE).settle();
        check(initial * (128.0_f64 / 0.002).powf(0.1));
    }
}
