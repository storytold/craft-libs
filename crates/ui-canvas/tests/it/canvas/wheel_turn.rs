//! Page turns use the wheel service's gesture total and only the share delivered to this pass.

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, Wheel, WheelPhase, WheelUnit};
use craft_keymap::Mods;
use craft_ui::canvas::{Canvas, NavigationOptions, TurnAxis, canvas_space, wheel_turn};
use craft_ui::contract::ShowContainer as _;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, TouchPhase, Vec2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn share(unit: WheelUnit, scroll: Vec2, gathered: Vec2) -> Wheel {
    let mut wheel = Wheel::new(scroll, Mods::NONE, unit, WheelPhase::Move);
    wheel.gathered = gathered;
    wheel
}

#[trial]
fn a_wheel_turns_a_page_per_notch_and_a_swipe_once_along_its_axis() {
    let notch = 18.0;
    let mut gathered = Vec2::ZERO;
    for y in [-18.0, -18.0, -54.0, 18.0, 36.0] {
        let delta = vec2(0.0, y);
        gathered += delta;
        let wheel = share(WheelUnit::Line, delta, gathered);
        let direction = Some(y < 0.0);
        assert_eq!(wheel_turn(&wheel, direction, notch, TurnAxis::Vertical), direction, "fast notches turn immediately in either direction");
        let tail = share(WheelUnit::Line, Vec2::ZERO, gathered);
        assert_eq!(wheel_turn(&tail, direction, notch, TurnAxis::Vertical), None, "no smoothed tail turns another page");
    }
    // Unknown is a valid device source for fractional lines on Windows and Linux.
    for direction in [-1.0, 1.0] {
        let half = vec2(0.0, direction * 9.0);
        assert_eq!(wheel_turn(&share(WheelUnit::Line, half, half), Some(direction < 0.0), notch, TurnAxis::Vertical), None);
        assert_eq!(
            wheel_turn(&share(WheelUnit::Line, half, half * 2.0), Some(direction < 0.0), notch, TurnAxis::Vertical),
            Some(direction < 0.0),
            "the second half crosses one notch"
        );
    }
    let first = share(WheelUnit::Point, vec2(-24.0, -4.0), vec2(-24.0, -4.0));
    assert_eq!(wheel_turn(&first, Some(true), notch, TurnAxis::Stronger), Some(true), "a sideways swipe turns forward");
    assert_eq!(wheel_turn(&first, Some(true), notch, TurnAxis::Vertical), None, "the same swipe does not reach a vertical notch");
    let later = share(WheelUnit::Point, vec2(-60.0, -4.0), vec2(-84.0, -8.0));
    assert_eq!(wheel_turn(&later, Some(true), notch, TurnAxis::Stronger), None, "one swipe turns only once");
    let back = share(WheelUnit::Point, vec2(84.0, 8.0), Vec2::ZERO);
    assert_eq!(wheel_turn(&back, Some(false), notch, TurnAxis::Stronger), Some(false), "returning to the gesture's start turns back");
    let tie = share(WheelUnit::Point, vec2(24.0, -24.0), vec2(24.0, -24.0));
    assert_eq!(wheel_turn(&tie, Some(true), notch, TurnAxis::Stronger), Some(true), "equal magnitudes choose vertical");
    for edge in [None, Some(false)] {
        assert_eq!(wheel_turn(&first, edge, notch, TurnAxis::Stronger), None, "a turn needs its matching edge");
    }
    let mut moved = first;
    moved.moved = true;
    assert_eq!(wheel_turn(&moved, Some(true), notch, TurnAxis::Stronger), None, "a gesture that panned cannot turn");
    for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(wheel_turn(&first, Some(true), invalid, TurnAxis::Stronger), None);
    }
    let invalid = share(WheelUnit::Line, vec2(0.0, f32::INFINITY), vec2(0.0, f32::NAN));
    assert_eq!(wheel_turn(&invalid, Some(true), notch, TurnAxis::Vertical), None);

    // The canvas's take_wheel path delivers no share to a second pass in one frame.
    let turns = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&turns);
    let room = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
    let view = Rc::new(Cell::new(CanvasView::new(room, Point::new(50.0, 50.0), 1.0)));
    let shown = Rc::clone(&view);
    let options = NavigationOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let canvas = Canvas::new("Pages").document(Size::new(100.0, 100.0)).view(shown.get()).show_at(ui, room, |_, body| {
            if let Some(wheel) = canvas_space(&body.env).and_then(|space| space.wheel())
                && let Some(turn) = wheel_turn(&wheel, Some(true), f64::from(options.wheel_line), TurnAxis::Vertical)
            {
                seen.borrow_mut().push(turn);
            }
        });
        shown.set(canvas.output.view.unwrap_or(shown.get()));
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the wheel page-turn trial runs each frame twice");
        }
    });
    fixture.room(room.size()).settle();
    fixture.frame(vec![pointer::moved(room.center())]);
    let event = || Event::MouseWheel {
        unit: MouseWheelUnit::Line,
        delta: vec2(0.0, -1.0),
        phase: TouchPhase::Move,
        source: MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    };
    fixture.frame(vec![event()]);
    let first_turns = turns.borrow().len();
    assert_eq!(turns.borrow().as_slice(), &[true], "one input turns once across both passes");
    fixture.idle(3);
    assert_eq!(turns.borrow().len(), first_turns, "passes with no input turn nothing");
    fixture.frame(vec![event()]);
    assert_eq!(turns.borrow().len(), first_turns + 1, "the next notch still turns immediately");
}
