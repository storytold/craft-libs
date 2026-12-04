//! `GradientOverlay` and the gradient line geometry, through the public API.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
use craft_color_ui::ui::gradient::{ColorStop, GradientStops, StopRef};
use craft_draw::ui::gradient::GradientOverlay;
use craft_draw::ui::gradient::gradient_line::{GradientLine, LineGradient};
use craft_theme::Srgba;
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

fn black() -> Srgba {
    Srgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }
}

fn gradient() -> LineGradient {
    LineGradient::new(
        GradientLine::new(Point::new(20.0, 100.0), Point::new(220.0, 100.0)),
        GradientStops::new(vec![ColorStop::new(0.0, black()), ColorStop::new(0.5, black()), ColorStop::new(1.0, black())]),
    )
}

struct Shown {
    fixture: Fixture,
    value: Rc<RefCell<LineGradient>>,
    selected: Rc<RefCell<Option<StopRef>>>,
    /// How many color requests the overlay made.
    requested: Rc<RefCell<usize>>,
}

fn shown() -> Shown {
    shown_with(gradient(), None)
}

fn shown_with(initial: LineGradient, tear_off_distance: Option<f32>) -> Shown {
    let value = Rc::new(RefCell::new(initial));
    let selected = Rc::new(RefCell::new(None));
    let requested = Rc::new(RefCell::new(0));
    let (held, chosen, asked) = (Rc::clone(&value), Rc::clone(&selected), Rc::clone(&requested));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let mut value = held.borrow_mut();
            let mut selection = chosen.borrow_mut();
            let mut overlay = GradientOverlay::new("Gradient", Bind::bound(&mut *value)).shared_selection(Bind::bound(&mut *selection));
            if let Some(distance) = tear_off_distance {
                overlay = overlay.tear_off_distance(distance);
            }
            let out = overlay.show_at(ui, body.rect);
            *asked.borrow_mut() += usize::from(out.color_requested.is_some());
            out
        });
    });
    fixture.settle();
    Shown { fixture, value, selected, requested }
}

#[trial]
fn an_overridden_tear_off_distance_includes_the_boundary_and_both_ends() {
    let mut initial = gradient();
    let shift = craft_behavior::kurbo::Vec2::new(120.0, 40.0);
    initial.line.start += shift;
    initial.line.end += shift;
    for (delta, left, moved) in [
        (egui::vec2(0.0, 99.0), 3, Some(0.5)),
        (egui::vec2(0.0, -100.0), 2, None),
        (egui::vec2(195.0, 0.0), 3, Some(1.0)),
        (egui::vec2(-195.0, 0.0), 3, Some(0.0)),
        (egui::vec2(200.0, 0.0), 2, None),
        (egui::vec2(-200.0, 0.0), 2, None),
    ] {
        let mut s = shown_with(initial.clone(), Some(100.0));
        let stop = s.fixture.by_label("Color stop 2 of 3").expect("the middle stop");
        s.fixture.drag(&stop, delta).settle();
        let value = s.value.borrow();
        assert_eq!(value.stops.color.len(), left, "drag {delta:?}");
        if let Some(location) = moved {
            assert_eq!(value.stops.color[1].location, location, "drag {delta:?} clamps to the line");
        }
    }
}

#[trial]
fn the_default_tear_off_and_two_stop_minimum_still_apply() {
    let mut default = shown();
    let middle = default.fixture.by_label("Color stop 2 of 3").expect("the middle stop");
    default.fixture.drag(&middle, egui::vec2(0.0, 37.0)).settle();
    assert_eq!(default.value.borrow().stops.color.len(), 2);

    let mut initial = gradient();
    initial.stops.color.remove(0);
    let mut minimum = shown_with(initial, Some(100.0));
    let stop = minimum.fixture.by_label("Color stop 1 of 2").expect("the interior stop");
    minimum.fixture.drag(&stop, egui::vec2(0.0, 101.0)).settle();
    assert_eq!(minimum.value.borrow().stops.color.len(), 2);
}

/// The pointer drifting while the second press of a double click on a stop is held asks for its color and moves
/// nothing; the next drag moves the stop again.
#[trial]
fn a_double_click_that_drifts_requests_the_color_and_leaves_the_gradient_as_it_was() {
    let mut s = shown();
    let stop = s.fixture.by_label("Color stop 2 of 3").expect("the overlay shows its stops as parts");
    let before = s.value.borrow().clone();
    s.fixture.click(&stop).drag(&stop, egui::vec2(30.0, 0.0)).settle();
    assert_eq!(*s.requested.borrow(), 1, "the second press asks for the color");
    assert_eq!(*s.value.borrow(), before, "the drift moves nothing");
    s.fixture.advance(1.0).drag(&stop, egui::vec2(30.0, 0.0)).settle();
    assert!(s.value.borrow().stops.color[1].location > before.stops.color[1].location, "a drag of its own moves the stop");
}

#[trial]
fn a_cancelled_press_on_a_stop_leaves_the_selection_as_it_was() {
    let mut s = shown();
    let stop = s.fixture.by_label("Color stop 2 of 3").expect("the overlay shows its stops as parts");
    s.fixture.press(&stop);
    assert_eq!(*s.selected.borrow(), Some(StopRef::Color(1)), "the press selects the stop");
    s.fixture.key(Key::Escape, Modifiers::NONE);
    s.fixture.release(&stop);
    s.fixture.settle();
    assert_eq!(*s.selected.borrow(), None);
}
