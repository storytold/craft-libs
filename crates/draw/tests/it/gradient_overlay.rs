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
    selected: Rc<RefCell<Option<StopRef>>>,
}

fn shown() -> Shown {
    let held = Rc::new(RefCell::new(gradient()));
    let selected = Rc::new(RefCell::new(None));
    let chosen = Rc::clone(&selected);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let mut value = held.borrow_mut();
            let mut selection = chosen.borrow_mut();
            GradientOverlay::new("Gradient", Bind::bound(&mut *value)).shared_selection(Bind::bound(&mut *selection)).show_at(ui, body.rect)
        });
    });
    fixture.settle();
    Shown { fixture, selected }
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
