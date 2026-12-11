//! `GradientOverlay` and the gradient line geometry, through the public API.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
use craft_color_ui::ui::gradient::{ColorStop, GradientStops, StopRef, StopRow};
use craft_draw::ui::gradient::GradientOverlay;
use craft_draw::ui::gradient::gradient_line::{GradientLine, LineGradient};
use craft_theme::Srgba;
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, trial};
use egui::epaint::ColorMode;
use egui::{Color32, Key, Modifiers, Pos2, Rect, Shape};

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
    /// How many times the overlay asked for the gradient's removal.
    deleted: Rc<RefCell<usize>>,
}

fn shown() -> Shown {
    shown_with(gradient())
}

fn shown_with(gradient: LineGradient) -> Shown {
    let value = Rc::new(RefCell::new(gradient));
    let selected = Rc::new(RefCell::new(None));
    let requested = Rc::new(RefCell::new(0));
    let deleted = Rc::new(RefCell::new(0));
    let (held, chosen, asked, removed) = (Rc::clone(&value), Rc::clone(&selected), Rc::clone(&requested), Rc::clone(&deleted));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let mut value = held.borrow_mut();
            let mut selection = chosen.borrow_mut();
            let out =
                GradientOverlay::new("Gradient", Bind::bound(&mut *value)).shared_selection(Bind::bound(&mut *selection)).show_at(ui, body.rect);
            *asked.borrow_mut() += usize::from(out.color_requested.is_some());
            *removed.borrow_mut() += usize::from(out.delete_requested);
            out
        });
    });
    fixture.settle();
    Shown { fixture, value, selected, requested, deleted }
}

/// A click on an end selects the colour stop there, and Delete or Backspace then asks for the whole gradient's removal
/// instead of removing that stop; a middle stop still removes itself, and a drag of an end still moves the end.
#[trial]
fn a_click_on_an_end_selects_its_stop_and_delete_then_asks_to_remove_the_gradient() {
    let mut s = shown();
    let before = s.value.borrow().clone();
    let last = before.stops.color.len() - 1;
    for (label, stop, key) in [("Start point", 0, Key::Delete), ("End point", last, Key::Backspace)] {
        let end = s.fixture.by_label(label).expect("the overlay shows its ends as parts");
        let asked = *s.deleted.borrow();
        s.fixture.click(&end).settle();
        assert_eq!(*s.selected.borrow(), Some(StopRef::Color(stop)), "a click on the {label} selects the stop there");
        s.fixture.key(key, Modifiers::NONE).settle();
        assert!(*s.deleted.borrow() > asked, "{key:?} on the {label} asks for the gradient's removal");
        assert_eq!(*s.value.borrow(), before, "{key:?} on the {label} keeps its stop");
        s.fixture.advance(1.0);
    }

    let asked = *s.deleted.borrow();
    let middle = s.fixture.by_label("Color stop 2 of 3").expect("the overlay shows its stops as parts");
    s.fixture.click(&middle).settle();
    s.fixture.key(Key::Delete, Modifiers::NONE).settle();
    assert!(s.value.borrow().stops.color.len() < before.stops.color.len(), "Delete on a middle stop removes it");
    assert_eq!(*s.deleted.borrow(), asked, "a middle stop asks for no removal");

    s.fixture.advance(1.0);
    let end = s.fixture.by_label("End point").expect("the overlay shows its ends as parts");
    s.fixture.drag(&end, egui::vec2(0.0, 30.0)).settle();
    assert_ne!(s.value.borrow().line.end, before.line.end, "a drag of the end moves it");
}

/// With no colour stops there is no stop at an end to select, so Delete on an end asks for no removal.
#[trial]
fn delete_on_an_end_with_no_stops_asks_for_no_removal() {
    let mut empty = gradient();
    empty.stops = GradientStops::new(vec![]);
    let mut s = shown_with(empty);
    for label in ["Start point", "End point"] {
        let end = s.fixture.by_label(label).expect("the overlay shows its ends as parts");
        s.fixture.click(&end).settle();
        s.fixture.key(Key::Delete, Modifiers::NONE).settle();
        assert_eq!(*s.deleted.borrow(), 0, "Delete on the {label} with no stops asks for no removal");
        s.fixture.advance(1.0);
    }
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

fn diamond_outline(fixture: &mut Fixture, at: Pos2) -> (f32, Color32) {
    fixture
        .frame_shapes()
        .into_iter()
        .find_map(|shape| {
            let Shape::Path(path) = shape else { return None };
            if !path.closed || path.points.len() != 4 || path.stroke.width <= 0.0 || (Rect::from_points(&path.points).center() - at).length() > 0.5 {
                return None;
            }
            match path.stroke.color {
                ColorMode::Solid(color) => Some((path.stroke.width, color)),
                _ => None,
            }
        })
        .expect("the midpoint diamond has a visible outline")
}

#[trial]
fn the_midpoint_outline_marks_keyboard_focus_but_not_pointer_selection() {
    let mut s = shown();
    let midpoint = s.fixture.by_label("Midpoint 1").expect("the first midpoint is accessible");
    let selected = Some(StopRef::Midpoint(StopRow::Color, 0));
    let neutral = diamond_outline(&mut s.fixture, midpoint.center());

    // The canvas is its own Tab stop, ahead of the overlay's roving group.
    s.fixture.key(Key::Tab, Modifiers::NONE).settle();
    s.fixture.key(Key::Tab, Modifiers::NONE).settle();
    for _ in 0..4 {
        if *s.selected.borrow() == selected {
            break;
        }
        s.fixture.key(Key::PageDown, Modifiers::NONE).settle();
    }
    assert_eq!(*s.selected.borrow(), selected, "Page Down reaches the midpoint through the overlay's keyboard group");
    assert_eq!(s.fixture.tree().focused_key(), midpoint.node, "keyboard navigation focuses the accessible midpoint");
    let keyboard = diamond_outline(&mut s.fixture, midpoint.center());
    assert!(keyboard.0 > neutral.0, "keyboard focus thickens the outline");
    assert_ne!(keyboard.1, neutral.1, "keyboard focus changes the outline color");

    s.fixture.key(Key::PageDown, Modifiers::NONE).settle();
    assert_eq!(*s.selected.borrow(), Some(StopRef::Color(1)), "the next stop gets keyboard focus");
    assert_eq!(diamond_outline(&mut s.fixture, midpoint.center()), neutral);

    s.fixture.click(&midpoint).settle();
    assert_eq!(*s.selected.borrow(), selected, "a click still selects the midpoint");
    assert_eq!(diamond_outline(&mut s.fixture, midpoint.center()), neutral, "pointer selection keeps its neutral outline");
}
