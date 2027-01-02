//! The Blur Gallery's pins: the model's handles and drags, the overlay's pointer and keys, and the panel.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::kurbo::Point;
use craft_behavior::{CanvasView, Cursor, CursorIcon};
use craft_imaging::ui::blur_pins::{
    AXIS_HANDLES, BlurGrab, BlurKind, BlurPin, BlurPins, BlurPinsOverlay, BlurPinsPanel, DEFAULT_AMOUNT, IrisShape, PinReach, drag, feather_handles,
    grab, iris_point, round_handle,
};
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect, pos2};

const BOUNDS: [f64; 4] = [0.0, 0.0, 1000.0, 800.0];

fn reach() -> PinReach {
    PinReach::new(9.0, 24.0, 5.0, 5.0)
}

/// One screen point per document pixel.
fn view() -> CanvasView {
    CanvasView::new(Rect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 800.0)), Point::new(500.0, 400.0), 1.0)
}

fn start(kind: BlurKind) -> BlurPins {
    BlurPins::new(kind, BOUNDS, BlurPin::new(0.0, 0.0, DEFAULT_AMOUNT))
}

fn screen(point: Point) -> Pos2 {
    view().to_screen(point)
}

fn dragged(pins: &mut BlurPins, grab: BlurGrab, to: Point) {
    let start = pins.clone();
    let from = pins.to_document(&start.pins[0]);
    drag(pins, grab, &start, from, to);
}

// Iris handles: an axis handle sets its radius, the square the roundness, a feather dot the feather; `clean` puts each
// back in range.
#[trial]
fn blur_pins_iris_handles_resize_turn_round_and_feather() {
    let mut pins = start(BlurKind::Iris);
    let pin = pins.pins[0];
    let Some(shape) = pin.iris else { panic!("an Iris pin has a shape") };
    assert_eq!(shape, IrisShape::iris());
    let centre = pins.to_document(&pin);

    // The press grabs each handle of the selected pin.
    let at = |u: f64, v: f64| screen(iris_point(&pins, &pin, shape, u, v));
    assert_eq!(grab(&pins, &view(), at(AXIS_HANDLES[0].0, AXIS_HANDLES[0].1), &reach()), BlurGrab::axis(0, 0));
    assert_eq!(grab(&pins, &view(), at(round_handle(shape).0, round_handle(shape).1), &reach()), BlurGrab::round(0));
    let dot = feather_handles(shape)[2];
    assert_eq!(grab(&pins, &view(), at(dot.0, dot.1), &reach()), BlurGrab::feather(0, 2));

    // Dragging +u out to 0.5 of the short side (400 px) turns nothing and sets radius_x.
    dragged(&mut pins, BlurGrab::axis(0, 0), Point::new(centre.x + 400.0, centre.y));
    let Some(resized) = pins.pins[0].iris else { panic!("shape") };
    assert!((resized.radius_x - 0.5).abs() < 1e-9 && resized.angle.abs() < 1e-9);
    // Dragging +v straight right turns the shape by a quarter turn (its +v axis points right).
    dragged(&mut pins, BlurGrab::axis(0, 1), Point::new(centre.x + 200.0, centre.y));
    let Some(turned) = pins.pins[0].iris else { panic!("shape") };
    assert!((turned.radius_y - 0.25).abs() < 1e-9 && (turned.angle + 90.0).abs() < 1e-9);

    // The square far out is a rectangle (roundness 100), at the centre an ellipse.
    let mut pins = start(BlurKind::Iris);
    dragged(&mut pins, BlurGrab::round(0), Point::new(centre.x + 5000.0, centre.y - 5000.0));
    assert!((pins.pins[0].iris.map_or(0.0, |s| s.roundness) - 100.0).abs() < 1e-9);
    dragged(&mut pins, BlurGrab::round(0), centre);
    assert!(pins.pins[0].iris.map_or(1.0, |s| s.roundness).abs() < 1e-9);

    // A feather dot at the shape's edge sets 1, clamped to 0.99; at the centre 0.
    dragged(&mut pins, BlurGrab::feather(0, 0), Point::new(centre.x + 5000.0, centre.y));
    assert_eq!(pins.pins[0].iris.map(|s| s.feather), Some(0.99));
    dragged(&mut pins, BlurGrab::feather(0, 0), centre);
    assert_eq!(pins.pins[0].iris.map(|s| s.feather), Some(0.0));

    let wild = IrisShape::new(9.0, f64::NAN, 270.0, -4.0, 3.0).clean();
    assert_eq!(wild, IrisShape::new(1.0, 0.25, -90.0, 0.0, 0.99));
}

// A whole turn of the ring sweeps the full range (Spin: 360°), clamped at the ends.

// A new pin copies the selected pin's amount and shape.

// The cursor over each grab: Alias, Move, ResizeVertical, Grab, Crosshair (Default for Tilt-Shift).

const CANVAS: [f64; 4] = [0.0, 0.0, 400.0, 300.0];

fn pins_of(kind: BlurKind, amounts: &[f64]) -> BlurPins {
    let mut pins = BlurPins::new(kind, CANVAS, BlurPin::new(0.5, 0.5, 15.0));
    pins.pins = amounts.iter().enumerate().map(|(i, &amount)| BlurPin::new(0.25 + 0.5 * i as f64 / amounts.len() as f64, 0.5, amount)).collect();
    pins.selected = Some(0);
    pins.clean();
    pins
}

struct Overlay {
    fixture: Fixture,
    pins: Rc<RefCell<BlurPins>>,
    /// How many edit events the overlay reported.
    edits: Rc<Cell<usize>>,
    view: Rc<Cell<Option<CanvasView>>>,
    /// The presses the overlay left to the host.
    ignored: Rc<RefCell<Vec<Pos2>>>,
}

fn overlay(pins: BlurPins) -> Overlay {
    overlay_with_rerun(pins, false)
}

fn overlay_with_rerun(pins: BlurPins, rerun: bool) -> Overlay {
    let pins = Rc::new(RefCell::new(pins));
    let view = Rc::new(Cell::new(None));
    let ignored = Rc::new(RefCell::new(Vec::new()));
    let edits = Rc::new(Cell::new(0));
    let count = Rc::clone(&edits);
    let (shown_pins, shown_view, seen) = (Rc::clone(&pins), Rc::clone(&view), Rc::clone(&ignored));
    let mut fixture = Fixture::new(move |ui| {
        if rerun && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs the pass again");
        }
        let room = ui.available_rect_before_wrap();
        let canvas_view = CanvasView::new(room, Point::new(200.0, 150.0), 1.0);
        shown_view.set(Some(canvas_view));
        let shown = Canvas::new("Document").view(canvas_view).show(ui, |ui, body| {
            let mut held = shown_pins.borrow_mut();
            BlurPinsOverlay::new("Blur pins", Bind::bound(&mut *held)).show_at(ui, body.rect)
        });
        count.set(count.get() + shown.inner.as_ref().map_or(0, |output| output.edit.events.len()));
        if let Some(press) = shown.inner.and_then(|output| output.ignored_press) {
            seen.borrow_mut().push(press.pos);
        }
    });
    fixture.settle();
    Overlay { fixture, pins, edits, view, ignored }
}

impl Overlay {
    fn at(&self, x: f64, y: f64) -> Pos2 {
        self.view.get().expect("shown").to_screen(Point::new(x, y))
    }

    fn press(&mut self, at: Pos2) {
        self.fixture.frame(vec![pointer::moved(at)]);
        self.fixture.frame(vec![pointer::press(at)]);
    }

    fn move_to(&mut self, at: Pos2) {
        self.fixture.frame(vec![pointer::moved(at)]);
    }

    fn release(&mut self, at: Pos2) {
        self.fixture.frame(vec![pointer::release(at)]);
        self.fixture.frame(Vec::new());
    }
}

// Page picks a pin as a keyboard part, arrows move it, and the part is named "Pin 2, Blur 15 px".

// A Spin Blur pin's part is named with its angle and the degree unit.

// Add Pin puts a pin at the middle of the bounds, selected: the keyboard path to creating a pin.

// The panel shows Blur (Spin: Blur Angle) for the selected pin, "No pin selected" without one, and the kind's hints.

// A drag on the selected pin's ring turns the amount frame by frame: a quarter turn clockwise on screen adds a quarter
// of the range, and the turns add up past a half turn.
#[trial]
fn blur_pins_ring_drag_turns_the_amount_over_several_frames() {
    let mut o = overlay(pins_of(BlurKind::Field, &[15.0]));
    let centre = o.at(100.0, 150.0);
    assert!((o.pins.borrow().pins[0].x - 0.25).abs() < 1e-9);
    // The ring is where the pointer shows the ring's cursor.
    let mut radius = None;
    for step in 1..=200u16 {
        let distance = f32::from(step) / 2.0;
        o.move_to(centre + egui::Vec2::new(distance, 0.0));
        if craft_ui::runtime::cursor::current(o.fixture.ctx()) == Some(Cursor::System(CursorIcon::Alias)) {
            radius = Some(distance);
            break;
        }
    }
    let radius = radius.expect("the pointer meets the ring");
    let on_ring = |quarter: u8| centre + egui::Vec2::angled(std::f32::consts::FRAC_PI_2 * f32::from(quarter)) * radius;
    o.press(on_ring(0));
    for quarter in 1..=3 {
        o.move_to(on_ring(quarter));
    }
    o.release(on_ring(3));
    // Three quarter turns: 15 + 0.75 * 500.
    let amount = o.pins.borrow().pins[0].amount;
    assert!((amount - 390.0).abs() < 1.0, "{amount}");
}

/// Two pins of 15 and 30 px under the panel, with a drag that holds the first pin's amount slider. Gives the fixture, the
/// pins, where the pointer holds and the amount that the drag gave the pin.
fn held_amount() -> (Fixture, Rc<RefCell<BlurPins>>, Pos2, f64) {
    let pins = Rc::new(RefCell::new(pins_of(BlurKind::Field, &[15.0, 30.0])));
    let shown = Rc::clone(&pins);
    let mut fixture = Fixture::new(move |ui| {
        let _ = BlurPinsPanel::new(&mut shown.borrow_mut()).show(ui);
    });
    fixture.settle();
    let (from, by) = (fixture.by_role(Role::SLIDER)[0].center(), egui::Vec2::new(30.0, 0.0));
    fixture.drag_hold_at(from, by);
    let amount = pins.borrow().pins[0].amount;
    assert!(![15.0, 30.0].contains(&amount), "the dragged amount shows at once: {amount}");
    (fixture, pins, from + by, amount)
}

/// Escape during an edit of the amount puts the pin's amount back. After the app selected another pin with the same
/// amount, it leaves both pins alone.
#[trial]
fn escape_in_the_amount_field_changes_only_the_pin_that_was_edited() {
    for app_selects in [false, true] {
        let (mut fixture, pins, at, amount) = held_amount();
        if app_selects {
            let mut pins = pins.borrow_mut();
            pins.pins[1].amount = amount;
            pins.selected = Some(1);
        }
        fixture.settle();
        fixture.key(Key::Escape, Modifiers::NONE).release_at(at).settle();
        let amounts = pins.borrow().pins.iter().map(|pin| pin.amount).collect::<Vec<_>>();
        let expected = if app_selects { [amount, amount] } else { [15.0, 30.0] };
        assert_eq!(amounts, expected, "the app selects another pin: {app_selects}");
    }
}

/// A change of the pins by the app, which gets the amount that the edit gave the first pin.
type PinChange = fn(&mut BlurPins, f64);

/// The app removes the first pin, or replaces it, during an edit of its amount. The pin that is then at its index has the
/// edited amount too, and Escape leaves that pin alone. After the app adds a pin behind it, Escape still puts the amount
/// back.
#[trial]
fn escape_leaves_a_pin_that_took_the_place_of_the_edited_one() {
    let remove: PinChange = |pins, amount| {
        pins.pins[1].amount = amount;
        pins.pins.remove(0);
    };
    let replace: PinChange = |pins, amount| pins.pins[0] = BlurPin::new(0.9, 0.9, amount);
    let add: PinChange = |pins, _| pins.pins.push(BlurPin::new(0.9, 0.9, 50.0));
    for (case, change) in [("removes", remove), ("replaces", replace), ("adds one behind", add)] {
        let (mut fixture, pins, at, amount) = held_amount();
        change(&mut pins.borrow_mut(), amount);
        assert_eq!(pins.borrow().selected, Some(0), "the app {case} the pin and keeps the selected index");
        fixture.settle();
        fixture.key(Key::Escape, Modifiers::NONE).release_at(at).settle();
        let amounts = pins.borrow().pins.iter().map(|pin| pin.amount).collect::<Vec<_>>();
        let expected = match case {
            "removes" => vec![amount],
            "replaces" => vec![amount, 30.0],
            _ => vec![15.0, 30.0, 50.0],
        };
        assert_eq!(amounts, expected, "the app {case} the pin");
    }
}

/// Assistive technology sets a pin's amount, up to its kind's most, and selects the pin; a request during a drag is
/// dropped.
#[trial]
fn blur_pins_take_an_amount_from_assistive_technology() {
    let mut o = overlay_with_rerun(pins_of(BlurKind::Field, &[15.0, 40.0]), true);
    let pins: Vec<_> = o.fixture.by_role(Role::SLIDER);
    let amount = |o: &Overlay, target: &Target| o.fixture.tree().numeric_of(target.node).and_then(|number| number.value);
    let second = *pins.iter().find(|pin| amount(&o, pin) == Some(40.0)).expect("the second pin has a node");
    let shown = amount(&o, &second).expect("the pin has an amount");
    o.fixture.access(AccessActionKind::SetValue(shown), &second).settle();
    assert_eq!(o.pins.borrow().selected, Some(0), "the same amount leaves the selection alone");

    for (asked, expected) in [(120.0, 120.0), (1e6, BlurKind::Field.max())] {
        o.fixture.access(AccessActionKind::SetValue(asked), &second).settle();
        let held = o.pins.borrow();
        assert_eq!((held.pins[0].amount, held.pins[1].amount, held.selected), (15.0, expected, Some(1)));
    }

    let centre = o.at(100.0, 150.0);
    o.press(centre);
    o.move_to(centre + egui::Vec2::new(30.0, 0.0));
    o.fixture.access(AccessActionKind::SetValue(1.0), &second).settle();
    assert_eq!(o.pins.borrow().pins[1].amount, BlurKind::Field.max());
}

// A press with Cmd (Ctrl) held is the host's: no pin is added and the overlay reports the press.
#[trial]
fn blur_pins_leave_a_cmd_press_to_the_host() {
    let mut o = overlay(pins_of(BlurKind::Field, &[15.0]));
    let empty = o.at(300.0, 250.0);
    o.fixture.hold(Modifiers::COMMAND);
    o.press(empty);
    o.release(empty);
    o.fixture.hold(Modifiers::NONE);
    assert_eq!(o.pins.borrow().pins.len(), 1, "no pin added");
    assert_eq!(*o.ignored.borrow(), [empty], "the press is reported for the host");
    o.press(empty);
    o.release(empty);
    assert_eq!(o.pins.borrow().pins.len(), 2, "a plain press adds a pin");
}

/// A slow drag smaller than slop turns the ring of the selected pin by the drag, wherever on the ring it begins; a click
/// does nothing, a slow one included. A slow click on another pin selects it and moves nothing.
#[trial]
fn blur_pins_slow_press_turns_the_ring_and_selects_a_pin() {
    let mut o = overlay(pins_of(BlurKind::Field, &[15.0, 15.0]));
    let centre = o.at(100.0, 150.0);
    let radius = (1..=200u16).map(|step| f32::from(step) / 2.0).find(|distance| {
        o.move_to(centre + egui::Vec2::new(*distance, 0.0));
        craft_ui::runtime::cursor::current(o.fixture.ctx()) == Some(Cursor::System(CursorIcon::Alias))
    });
    let at = centre + egui::Vec2::new(radius.expect("the pointer meets the ring"), 0.0);
    let by = egui::Vec2::new(0.0, 2.5);
    o.fixture.drag_at(at, by).settle();
    assert_eq!(o.pins.borrow().pins[0].amount, 15.0, "a click turns nothing");
    o.fixture.advance(1.0).drag_slowly_at(at, by).settle();
    let turned = o.pins.borrow().pins[0].amount;
    assert!(turned > 15.0, "a slow small drag turns it: {turned}");
    // The far side of the ring, dragged the other way: the same turn.
    let far = centre - (at - centre);
    o.edits.set(0);
    o.fixture.advance(1.0).drag_slowly_at(far, egui::Vec2::ZERO).settle();
    assert_eq!(o.edits.get(), 0, "a slow click edits nothing");
    o.fixture.advance(1.0).drag_slowly_at(far, -by).settle();
    let again = o.pins.borrow().pins[0].amount;
    assert!((again - turned - (turned - 15.0)).abs() < 0.01, "the ring turns by the drag alone: {again} after {turned}");

    let before = o.pins.borrow().pins[1];
    let other = o.at(200.0, 150.0);
    o.fixture.drag_slowly_at(other, by).settle();
    assert_eq!(o.pins.borrow().selected, Some(1), "a slow click selects the pin");
    assert_eq!(o.pins.borrow().pins[1].y, before.y, "and moves nothing");
}

/// A slow click on an iris handle beside its middle leaves the shape as it is, still or with a drift smaller than slop: a
/// drag puts the handle under the pointer. A drag past slop shapes the pin.
#[trial]
fn blur_pins_slow_click_on_a_handle_changes_nothing() {
    let start = pins_of(BlurKind::Iris, &[15.0]);
    let pin = start.pins[0];
    let shape = pin.iris.expect("an Iris pin has a shape");
    let handles = [("axis", AXIS_HANDLES[0]), ("round", round_handle(shape)), ("feather", feather_handles(shape)[0])];
    for (name, (u, v)) in handles {
        let mut o = overlay(start.clone());
        let handle = iris_point(&start, &pin, shape, u, v);
        let at = o.at(handle.x, handle.y) + egui::Vec2::new(2.0, 2.0);
        for drift in [egui::Vec2::ZERO, egui::Vec2::new(2.0, 1.0)] {
            o.fixture.advance(1.0).drag_slowly_at(at, drift).settle();
            assert_eq!(o.pins.borrow().pins[0], pin, "{name}: a slow click that drifts by {drift:?}");
        }
        o.fixture.advance(1.0).drag_at(at, egui::Vec2::new(-20.0, 16.0)).settle();
        assert_ne!(o.pins.borrow().pins[0].iris, pin.iris, "{name}: a drag past slop");
    }
}
