//! `GradientOverlay` and the gradient line geometry, through the public API.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::kurbo::Point;
use craft_behavior::{CanvasView, Cursor, CursorBadge, PaintedCursor};
use craft_color_ui::ui::gradient::{ColorStop, GradientStops, StopRef, StopRow};
use craft_draw::ui::gradient::GradientOverlay;
use craft_draw::ui::gradient::gradient_line::{GradientLine, LineGradient};
use craft_theme::Srgba;
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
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
    /// How many edits the overlay ended (a `Set` or a `Commit`), and how many passes it reported a turn.
    ended: Rc<RefCell<(usize, usize)>>,
    /// The host's read-only switch for the overlay.
    read_only: Rc<Cell<bool>>,
}

fn shown() -> Shown {
    shown_with(false)
}

/// The overlay over [`gradient`], with or without `arrows_turn`.
fn shown_with(arrows_turn: bool) -> Shown {
    shown_with_side_stop(arrows_turn, None)
}

fn shown_with_side_stop(arrows_turn: bool, color: Option<Srgba>) -> Shown {
    let value = Rc::new(RefCell::new(gradient()));
    let selected = Rc::new(RefCell::new(None));
    let requested = Rc::new(RefCell::new(0));
    let ended = Rc::new(RefCell::new((0, 0)));
    let read_only = Rc::new(Cell::new(false));
    let (held, chosen, asked, edits) = (Rc::clone(&value), Rc::clone(&selected), Rc::clone(&requested), Rc::clone(&ended));
    let locked = Rc::clone(&read_only);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let mut value = held.borrow_mut();
            let mut selection = chosen.borrow_mut();
            let mut overlay =
                GradientOverlay::new("Gradient", Bind::bound(&mut *value)).shared_selection(Bind::bound(&mut *selection)).read_only(locked.get());
            if arrows_turn {
                overlay = overlay.arrows_turn();
            }
            if let Some(color) = color {
                overlay = overlay.side_stop_color(color);
            }
            let out = overlay.show_at(ui, body.rect);
            *asked.borrow_mut() += usize::from(out.color_requested.is_some());
            let mut edits = edits.borrow_mut();
            edits.0 += usize::from(out.edit.events.committed().is_some());
            edits.1 += usize::from(out.turned);
            out
        });
    });
    fixture.settle();
    Shown { fixture, value, selected, requested, ended, read_only }
}

const FOREGROUND: Srgba = Srgba { r: 0.2, g: 0.4, b: 0.7, a: 1.0 };

fn line_start(shown: &Shown) -> Pos2 {
    shown.fixture.by_label("Start point").expect("the start handle is visible").center()
}

#[trial]
fn clicking_either_side_projects_and_selects_one_foreground_stop() {
    for y in [-23.0, -8.0, 8.0, 23.0] {
        let mut shown = shown_with_side_stop(false, Some(FOREGROUND));
        let along = 65.47_f32;
        let point = line_start(&shown) + egui::vec2(along, y);
        shown.fixture.frame(vec![egui::Event::PointerMoved(point)]).settle();
        let cursor = craft_ui::runtime::cursor::current(shown.fixture.ctx());
        shown.fixture.click_at(point).settle();
        let value = shown.value.borrow();
        assert_eq!(value.stops.color.len(), 4, "one stop added");
        assert_eq!(*shown.selected.borrow(), Some(StopRef::Color(1)));
        let stop = &value.stops.color[1];
        let rounded = (along / 200.0 * 1_000.0).round() / 1_000.0;
        assert!((stop.location - rounded).abs() < 1e-5, "the stop is projected and rounded to a tenth of a percent");
        assert_eq!(stop.color, FOREGROUND);
        assert_eq!(stop.midpoint, 0.5);
        assert_eq!(shown.ended.borrow().0, 1, "one completed edit for the host");
        assert_eq!(cursor, Some(Cursor::Painted(PaintedCursor::badged_arrow(true, CursorBadge::Add))));
    }
}

#[trial]
fn only_the_side_bands_and_start_extension_add_to_an_opted_in_gradient() {
    let mut shown = shown_with_side_stop(false, Some(FOREGROUND));
    let start = line_start(&shown);
    for offset in [egui::vec2(83.0, 0.0), egui::vec2(83.0, 7.0), egui::vec2(83.0, 24.0), egui::vec2(5.0, 18.0)] {
        let point = start + offset;
        shown.fixture.click_at(point).settle();
        assert_eq!(shown.value.borrow().stops.color.len(), 3, "no stop at {offset:?}");
        assert_eq!(shown.ended.borrow().0, 0);
    }

    shown.fixture.click_at(start - egui::vec2(19.0, 0.0)).settle();
    let value = shown.value.borrow();
    assert_eq!(value.stops.color.len(), 4);
    let Some(StopRef::Color(index)) = *shown.selected.borrow() else { panic!("the added stop is selected") };
    assert_eq!(value.stops.color[index].location, 0.0);
    assert_eq!(value.stops.color[index].color, FOREGROUND);
    assert_eq!(shown.ended.borrow().0, 1);
}

#[trial]
fn the_side_policy_is_opt_in_and_keyboard_add_uses_its_color() {
    let mut ordinary = shown();
    let start = line_start(&ordinary);
    ordinary.fixture.click_at(start + egui::vec2(83.0, 15.0)).settle();
    assert_eq!(ordinary.value.borrow().stops.color.len(), 3, "an ordinary overlay has no add band");
    ordinary.fixture.click_at(start + egui::vec2(83.0, 0.0)).settle();
    assert_eq!(ordinary.value.borrow().stops.color.len(), 4, "an ordinary overlay adds on the line");

    let mut opted_in = shown_with_side_stop(false, Some(FOREGROUND));
    focus_line(&mut opted_in);
    opted_in.fixture.key(Key::Insert, Modifiers::NONE).settle();
    let value = opted_in.value.borrow();
    let Some(StopRef::Color(index)) = *opted_in.selected.borrow() else { panic!("the keyboard selects the new stop") };
    assert_eq!(value.stops.color.len(), 4);
    assert_eq!(value.stops.color[index].color, FOREGROUND);
    assert_eq!(opted_in.ended.borrow().0, 1);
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

/// The line's angle in degrees, counter-clockwise on screen from the x axis (the document's y runs down).
fn angle(value: &LineGradient) -> f64 {
    let d = value.line.end - value.line.start;
    (-d.y).atan2(d.x).to_degrees()
}

fn length(value: &LineGradient) -> f64 {
    (value.line.end - value.line.start).hypot()
}

/// Presses `key` and returns the gradient before and after.
fn press(s: &mut Shown, key: Key, modifiers: Modifiers) -> (LineGradient, LineGradient) {
    let before = s.value.borrow().clone();
    s.fixture.key(key, modifiers).settle();
    (before, s.value.borrow().clone())
}

/// Focus on the overlay with nothing picked: Tab past the canvas.
fn focus_line(s: &mut Shown) {
    s.fixture.key(Key::Tab, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).settle();
}

/// Under `arrows_turn`, Right turns the line 1 degree clockwise about its start and Left back, Shift 15 times as far;
/// each press is one edit reported as a turn.
#[trial]
fn arrows_turn_the_line_about_its_start_and_shift_turns_farther() {
    let mut s = shown_with(true);
    focus_line(&mut s);
    let (before, right) = press(&mut s, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(right.line.start, before.line.start, "the start stays");
    let step = angle(&before) - angle(&right);
    assert!((step - 1.0).abs() < 1e-9, "Right turns 1 degree clockwise: {step}");
    assert!((length(&right) - length(&before)).abs() < 1e-9, "a turn keeps the length");
    assert_eq!(right.stops, before.stops);
    let (_, far) = press(&mut s, Key::ArrowRight, Modifiers::SHIFT);
    let far_step = angle(&right) - angle(&far);
    assert!((far_step - 15.0 * step).abs() < 1e-9, "Shift turns 15 times as far: {far_step}");
    let (_, left) = press(&mut s, Key::ArrowLeft, Modifiers::SHIFT);
    assert!((angle(&left) - angle(&right)).abs() < 1e-9, "Shift+Left turns back");
    assert_eq!(*s.ended.borrow(), (3, 3), "each press is one edit, reported as a turn");
}

/// Under `arrows_turn`, Up and Down change nothing and end no edit.
#[trial]
fn under_arrows_turn_up_and_down_do_nothing() {
    let mut s = shown_with(true);
    focus_line(&mut s);
    for key in [Key::ArrowUp, Key::ArrowDown] {
        for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
            let (before, after) = press(&mut s, key, modifiers);
            assert_eq!(after, before, "{key:?} {modifiers:?}");
        }
    }
    assert_eq!(*s.ended.borrow(), (0, 0));
}

/// A picked stop turns with the line under `arrows_turn`: it keeps its location and its selection.
#[trial]
fn under_arrows_turn_a_picked_stop_turns_with_the_line() {
    let mut s = shown_with(true);
    let stop = s.fixture.by_label("Color stop 2 of 3").expect("the overlay shows its stops as parts");
    s.fixture.click(&stop).settle();
    assert_eq!(*s.selected.borrow(), Some(StopRef::Color(1)), "the click selects the stop");
    let (before, after) = press(&mut s, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(after.line.start, before.line.start);
    assert!(angle(&after) < angle(&before), "Right turns the line clockwise");
    assert_eq!(after.stops, before.stops, "the stop stays where it was on the line");
    assert_eq!(*s.selected.borrow(), Some(StopRef::Color(1)));
    assert_eq!(*s.ended.borrow(), (1, 1));
}

/// A host that makes the focused overlay read-only in the pass of a Right gets no turn reported: the turn's `Set` is
/// refused.
#[trial]
fn under_arrows_turn_a_refused_turn_is_not_reported() {
    let mut s = shown_with(true);
    focus_line(&mut s);
    s.read_only.set(true);
    let (before, after) = press(&mut s, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(after, before, "a read-only overlay turns nothing");
    let (edits, turns) = *s.ended.borrow();
    assert!(turns <= edits, "every reported turn is an edit that reached the host: {turns} turns, {edits} edits");
}

/// Without `arrows_turn`, Right moves the picked part and turns nothing.
#[trial]
fn without_arrows_turn_right_moves_the_line() {
    let mut s = shown();
    focus_line(&mut s);
    let (before, after) = press(&mut s, Key::ArrowRight, Modifiers::NONE);
    assert!(after.line.start.x > before.line.start.x, "Right moves the line");
    assert_eq!(after.line.end - after.line.start, before.line.end - before.line.start, "and does not turn it");
    assert_eq!(*s.ended.borrow(), (1, 0));
}

/// A picked midpoint keeps its arrows under `arrows_turn`: Right moves it and the line stays.
#[trial]
fn under_arrows_turn_a_picked_midpoint_still_moves() {
    let mut s = shown_with(true);
    let midpoint = s.fixture.by_label("Midpoint 1").expect("the overlay shows its midpoints as parts");
    s.fixture.click(&midpoint).settle();
    let (before, after) = press(&mut s, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(after.line, before.line, "the line stays");
    assert!(after.stops.color[0].midpoint > before.stops.color[0].midpoint, "Right moves the midpoint");
    assert_eq!(s.ended.borrow().1, 0, "no turn reported");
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
