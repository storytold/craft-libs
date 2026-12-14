//! `GradientOverlay` and the gradient line geometry, through the public API.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
use craft_color_ui::ui::gradient::{ColorStop, GradientStops, StopRef, StopRow};
use craft_draw::ui::gradient::GradientOverlay;
use craft_draw::ui::gradient::LinePart;
use craft_draw::ui::gradient::gradient_line::{GradientLine, LineGradient};
use craft_draw::ui::gradient::gradient_overlay::GradientLineDraw;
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
    drawn: Rc<RefCell<Vec<GradientLineDraw>>>,
    draw_parts: Rc<RefCell<Vec<Option<LinePart>>>>,
    camera: Rc<Cell<(egui::Vec2, f64)>>,
    last_view: Rc<Cell<Option<CanvasView>>>,
}

fn shown() -> Shown {
    shown_with(false)
}

/// The overlay over [`gradient`], with or without `arrows_turn`.
fn shown_with(arrows_turn: bool) -> Shown {
    shown_options(arrows_turn, false)
}

fn shown_options(arrows_turn: bool, shift_draws_line: bool) -> Shown {
    let value = Rc::new(RefCell::new(gradient()));
    let selected = Rc::new(RefCell::new(None));
    let requested = Rc::new(RefCell::new(0));
    let ended = Rc::new(RefCell::new((0, 0)));
    let read_only = Rc::new(Cell::new(false));
    let drawn = Rc::new(RefCell::new(Vec::new()));
    let lines = Rc::clone(&drawn);
    let draw_parts = Rc::new(RefCell::new(Vec::new()));
    let parts = Rc::clone(&draw_parts);
    let (held, chosen, asked, edits) = (Rc::clone(&value), Rc::clone(&selected), Rc::clone(&requested), Rc::clone(&ended));
    let locked = Rc::clone(&read_only);
    let camera = Rc::new(Cell::new((egui::Vec2::ZERO, 1.0)));
    let last_view = Rc::new(Cell::new(None));
    let (camera_now, viewed) = (camera.clone(), last_view.clone());
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let (pan, zoom) = camera_now.get();
        let view = CanvasView::new(
            room,
            Point::new(f64::from(room.width()) / 2.0 + f64::from(pan.x), f64::from(room.height()) / 2.0 + f64::from(pan.y)),
            zoom,
        );
        viewed.set(Some(view));
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let mut value = held.borrow_mut();
            let mut selection = chosen.borrow_mut();
            let mut overlay =
                GradientOverlay::new("Gradient", Bind::bound(&mut *value)).shared_selection(Bind::bound(&mut *selection)).read_only(locked.get());
            if arrows_turn {
                overlay = overlay.arrows_turn();
            }
            if shift_draws_line {
                overlay = overlay.shift_draws_line();
            }
            let out = overlay.show_at(ui, body.rect);
            if let Some(line) = &out.line_draw {
                lines.borrow_mut().push(line.clone());
                parts.borrow_mut().push(out.picked);
            }
            *asked.borrow_mut() += usize::from(out.color_requested.is_some());
            let mut edits = edits.borrow_mut();
            edits.0 += usize::from(out.edit.events.committed().is_some());
            edits.1 += usize::from(out.turned);
            out
        });
    });
    fixture.settle();
    Shown { fixture, value, selected, requested, ended, read_only, drawn, draw_parts, camera, last_view }
}

/// A host may draw a fresh gradient from an overlay control without editing the old gradient. The request uses
/// the press itself as its origin, not the opposite endpoint, and its endpoint is not constrained to 45 degrees.
#[trial]
fn shift_can_draw_a_fresh_line_from_a_handle_the_line_or_a_color_stop() {
    use craft_behavior::GesturePhase;
    for part in ["Start point", "End point", "Color stop 2 of 3", "Gradient line"] {
        let mut s = shown_options(false, true);
        let before = s.value.borrow().clone();
        let start = s.fixture.by_label("Start point").unwrap().center();
        let end = s.fixture.by_label("End point").unwrap().center();
        // Stops are at 0/.5/1, so .25 is a midpoint diamond, above the line in hit priority. .35 is clear of both.
        let at = if part == "Gradient line" { start.lerp(end, 0.35) } else { s.fixture.by_label(part).unwrap().center() };
        *s.selected.borrow_mut() = Some(StopRef::Color(0));
        s.fixture.hold(Modifiers::SHIFT).drag_at(at, egui::vec2(37.0, 29.0)).settle();
        assert_eq!(*s.value.borrow(), before, "{part}: the bound fill stays untouched");
        assert_eq!(*s.selected.borrow(), Some(StopRef::Color(0)), "{part}: the old selection stays");
        assert_eq!(*s.ended.borrow(), (0, 0), "{part}: no old-fill edit");
        let draws = s.drawn.borrow();
        let expected_part = match part {
            "Start point" => LinePart::Start,
            "End point" => LinePart::End,
            "Color stop 2 of 3" => LinePart::Stop(1),
            _ => LinePart::Line,
        };
        assert!(s.draw_parts.borrow().iter().all(|picked| *picked == Some(expected_part)), "{part}: captured the intended control");
        let last = draws.last().expect("a line request");
        assert_eq!(last.phase, GesturePhase::Commit);
        let delta = last.line.end - last.line.start;
        assert!((delta.x - 37.0).abs() < 1e-6 && (delta.y - 29.0).abs() < 1e-6, "{part}: follows the unsnapped pointer");
        assert_eq!(draws.iter().filter(|draw| draw.phase == GesturePhase::Commit).count(), 1);
    }
}

/// Late Shift discards an already previewed edit before asking the host to draw the new line.
#[trial]
fn late_shift_restores_the_old_gradient_and_selection_before_requesting_a_new_line() {
    use craft_behavior::GesturePhase;
    let mut s = shown_options(false, true);
    let before = s.value.borrow().clone();
    *s.selected.borrow_mut() = Some(StopRef::Color(0));
    let at = s.fixture.by_label("End point").unwrap().center();
    s.fixture.drag_hold_at(at, egui::vec2(-35.0, 29.0));
    assert_ne!(*s.value.borrow(), before, "an ordinary drag first previews its edit");
    let to = at + egui::vec2(-87.0, 91.0);
    s.fixture.hold(Modifiers::SHIFT).frame(vec![egui::Event::PointerMoved(to)]).settle();
    assert_eq!(*s.value.borrow(), before, "the old edit is restored during the drag");
    assert_eq!(*s.selected.borrow(), Some(StopRef::Color(0)));
    assert!(s.drawn.borrow().iter().any(|draw| draw.phase == GesturePhase::Begin));
    s.fixture.release_at(to).settle();
    assert_eq!(*s.value.borrow(), before);
    assert_eq!(*s.ended.borrow(), (0, 0));
    let draws = s.drawn.borrow();
    let last = draws.last().unwrap();
    assert_eq!(last.phase, GesturePhase::Commit);
    assert_eq!(last.line.start, before.line.end, "the new line starts at the original press");
}

#[trial]
fn a_shift_click_or_cancelled_new_line_does_not_edit_the_gradient_or_selection() {
    use craft_behavior::GesturePhase;
    let mut s = shown_options(false, true);
    let before = s.value.borrow().clone();
    *s.selected.borrow_mut() = Some(StopRef::Color(0));
    let line = s.fixture.by_label("Start point").unwrap().center().lerp(s.fixture.by_label("End point").unwrap().center(), 0.35);
    s.fixture.hold(Modifiers::SHIFT).drag_at(line, egui::Vec2::ZERO).settle();
    assert_eq!(*s.value.borrow(), before, "a click adds no stop");
    assert!(s.drawn.borrow().is_empty(), "a click has no Begin and therefore no terminal phase");
    s.fixture.advance(1.0).drag_hold_at(line, egui::vec2(37.0, 29.0)).key(Key::Escape, Modifiers::NONE).release_at(line).settle();
    assert_eq!(*s.value.borrow(), before);
    assert_eq!(*s.selected.borrow(), Some(StopRef::Color(0)));
    assert_eq!(*s.ended.borrow(), (0, 0));
    assert!(s.drawn.borrow().iter().any(|draw| draw.phase == GesturePhase::Cancel));
}

#[trial]
fn hosts_without_new_line_requests_keep_shift_endpoint_snapping() {
    let mut s = shown();
    let at = s.fixture.by_label("End point").unwrap().center();
    s.fixture.hold(Modifiers::SHIFT).drag_at(at, egui::vec2(-87.0, 91.0)).settle();
    let value = s.value.borrow();
    let turns = angle(&value) / 45.0;
    assert!((turns - turns.round()).abs() < 1e-6, "the endpoint still snaps to a 45-degree ray");
    assert_eq!(*s.ended.borrow(), (1, 0));
    assert!(s.drawn.borrow().is_empty());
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

/// A real button-up event may carry different modifiers from the frame's held keys.
fn release_event(s: &mut Shown, at: Pos2, modifiers: Modifiers) {
    s.fixture
        .hold(Modifiers::NONE)
        .frame(vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers }])
        .settle();
}

fn line_lifecycle(draws: &[GradientLineDraw], terminal: craft_behavior::GesturePhase) {
    use craft_behavior::GesturePhase;
    assert_eq!(draws.first().map(|draw| draw.phase), Some(GesturePhase::Begin));
    assert_eq!(draws.last().map(|draw| draw.phase), Some(terminal));
    assert_eq!(draws.iter().filter(|draw| draw.phase == GesturePhase::Begin).count(), 1);
    assert_eq!(draws.iter().filter(|draw| matches!(draw.phase, GesturePhase::Commit | GesturePhase::Cancel)).count(), 1);
    assert!(draws.iter().skip(1).take(draws.len().saturating_sub(2)).all(|draw| draw.phase == GesturePhase::Update));
}

#[trial]
fn a_fresh_line_keeps_its_press_document_point_through_pan_zoom_and_late_shift() {
    use craft_behavior::GesturePhase;
    for late in [false, true] {
        for cancel in [false, true] {
            let mut s = shown_options(false, true);
            let before = s.value.borrow().clone();
            *s.selected.borrow_mut() = Some(StopRef::Color(0));
            let at = s.fixture.by_label("End point").unwrap().center();
            let origin = s.last_view.get().unwrap().to_doc(at);
            s.fixture.hold(if late { Modifiers::NONE } else { Modifiers::SHIFT }).drag_hold_at(at, egui::vec2(35.0, 29.0));
            s.camera.set((egui::vec2(10.0, -15.0), 2.0));
            let to = at + egui::vec2(87.0, 91.0);
            s.fixture.hold(Modifiers::SHIFT).frame(vec![egui::Event::PointerMoved(to)]).settle();
            assert_ne!(s.last_view.get().unwrap().to_doc(at), origin, "the camera change exercises a different document projection");
            let endpoint = s.last_view.get().unwrap().to_doc(to);
            assert_eq!(s.drawn.borrow().last().unwrap().line.end, endpoint, "the moving pointer uses the current view");
            if cancel {
                s.fixture.key(Key::Escape, Modifiers::NONE).settle();
                release_event(&mut s, to, Modifiers::NONE);
            } else {
                release_event(&mut s, to, Modifiers::NONE);
            }
            let draws = s.drawn.borrow();
            line_lifecycle(&draws, if cancel { GesturePhase::Cancel } else { GesturePhase::Commit });
            assert!(draws.iter().all(|draw| draw.line.start == origin), "the press point is fixed even when Shift arrives later");
            if cancel {
                assert_eq!(draws.last().unwrap().line.end, origin, "cancel retains the original document-space basis");
            } else {
                assert_eq!(draws.last().unwrap().line.end, endpoint);
            }
            assert_eq!(*s.value.borrow(), before);
            assert_eq!(*s.selected.borrow(), Some(StopRef::Color(0)));
            assert_eq!(*s.ended.borrow(), (0, 0));
        }
    }
}

#[trial]
fn a_cmd_modified_button_up_finishes_an_already_owned_line_request() {
    use craft_behavior::GesturePhase;
    let mut s = shown_options(false, true);
    let before = s.value.borrow().clone();
    *s.selected.borrow_mut() = Some(StopRef::Color(0));
    let at = s.fixture.by_label("End point").unwrap().center();
    let by = egui::vec2(37.0, 29.0);
    s.fixture.hold(Modifiers::SHIFT).drag_hold_at(at, by);
    assert!(s.drawn.borrow().iter().any(|draw| draw.phase == GesturePhase::Begin));
    release_event(&mut s, at + by, Modifiers::COMMAND);
    line_lifecycle(&s.drawn.borrow(), GesturePhase::Commit);
    assert_eq!(*s.value.borrow(), before);
    assert_eq!(*s.selected.borrow(), Some(StopRef::Color(0)));
    assert_eq!(*s.ended.borrow(), (0, 0));
}

#[trial]
fn shift_first_seen_in_the_button_up_event_keeps_the_ordinary_edit_route() {
    let mut reference = None;
    for opted_in in [false, true] {
        let mut s = shown_options(false, opted_in);
        let before = s.value.borrow().clone();
        let at = s.fixture.by_label("End point").unwrap().center();
        let by = egui::vec2(-87.0, 91.0);
        s.fixture.drag_hold_at(at, by);
        assert!(s.drawn.borrow().is_empty());
        release_event(&mut s, at + by, Modifiers::SHIFT);
        assert!(s.drawn.borrow().is_empty(), "release-only Shift cannot invent a terminal line without Begin");
        assert_eq!(*s.ended.borrow(), (1, 0), "the old fill's normal drag still commits");
        let after = s.value.borrow().clone();
        assert_ne!(after, before);
        if let Some(expected) = &reference {
            assert_eq!(&after, expected, "the opt-in does not change ordinary release routing");
        } else {
            reference = Some(after);
        }
    }
}

#[trial]
fn cancelling_a_shift_press_before_slop_reports_no_unstarted_line() {
    let mut s = shown_options(false, true);
    let before = s.value.borrow().clone();
    *s.selected.borrow_mut() = Some(StopRef::Color(0));
    let at = s.fixture.by_label("End point").unwrap().center();
    // The press event owns Shift even though the following frame's held modifiers are clear.
    s.fixture
        .hold(Modifiers::NONE)
        .frame(vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::SHIFT },
        ])
        .settle();
    s.fixture.key(Key::Escape, Modifiers::NONE).settle();
    release_event(&mut s, at, Modifiers::NONE);
    assert!(s.drawn.borrow().is_empty(), "without Begin there is no Cancel or Commit");
    assert_eq!(*s.value.borrow(), before);
    assert_eq!(*s.selected.borrow(), Some(StopRef::Color(0)));
    assert_eq!(*s.ended.borrow(), (0, 0));
}
