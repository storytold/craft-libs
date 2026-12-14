//! `GradientOverlay` and the gradient line geometry, through the public API.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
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

// Angle's circular stop arena (photocraft#18677), independent of the linear keyboard trials above.
struct AngleShown {
    fixture: Fixture,
    value: Rc<RefCell<LineGradient>>,
    selected: Rc<RefCell<Option<StopRef>>>,
    commits: Rc<Cell<usize>>,
    requested: Rc<RefCell<Vec<usize>>>,
}
fn angle_shown(style: craft_draw::ui::gradient::GradientStyle, locations: &[f32]) -> AngleShown {
    angle_shown_with(style, locations, false)
}
fn angle_shown_with(style: craft_draw::ui::gradient::GradientStyle, locations: &[f32], reverse: bool) -> AngleShown {
    let value = Rc::new(RefCell::new(LineGradient::new(
        GradientLine::new(Point::new(400.0, 300.0), Point::new(600.0, 300.0)),
        GradientStops::new(locations.iter().map(|t| ColorStop::new(*t, black())).collect()),
    )));
    let selected = Rc::new(RefCell::new(None));
    let commits = Rc::new(Cell::new(0));
    let requested = Rc::new(RefCell::new(Vec::new()));
    let (held, chosen, ended, requests) = (value.clone(), selected.clone(), commits.clone(), requested.clone());
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let mut value = held.borrow_mut();
            let mut selection = chosen.borrow_mut();
            let sampler = |_: &GradientStops, _: f32| Srgba::rgb(1.0, 0.0, 0.0);
            let overlay = GradientOverlay::new("Gradient", Bind::bound(&mut *value))
                .style(style)
                .midpoints(true)
                .arrows_turn()
                .sampler(&sampler)
                .shared_selection(Bind::bound(&mut *selection));
            let out = if reverse { overlay.reverse() } else { overlay }.show_at(ui, body.rect);
            if let Some(request) = out.color_requested {
                requests.borrow_mut().push(request.index);
            }
            if out.edit.events.committed().is_some() {
                ended.set(ended.get() + 1);
            }
        });
    });
    fixture.room(egui::vec2(800.0, 600.0)).settle();
    AngleShown { fixture, value, selected, commits, requested }
}
fn circle_style() -> craft_draw::ui::gradient::GradientStyle {
    craft_draw::ui::gradient::GradientStyle::Angle
}
fn center(s: &AngleShown) -> Pos2 {
    s.fixture.by_label("Start point").unwrap().center()
}
#[trial]
fn angle_stops_follow_clockwise_quarters_and_midpoints_are_inset() {
    let s = angle_shown(circle_style(), &[0.0, 0.25, 0.5, 0.75, 1.0]);
    let c = center(&s);
    for (i, delta) in [egui::vec2(200.0, 0.0), egui::vec2(0.0, 200.0), egui::vec2(-200.0, 0.0), egui::vec2(0.0, -200.0), egui::vec2(250.0, 0.0)]
        .into_iter()
        .enumerate()
    {
        let at = s.fixture.by_label(&format!("Color stop {} of 5", i + 1)).unwrap().center();
        assert!(at.distance(c + delta) < 0.01, "clockwise stop {i}: {at:?}");
    }
    let end = s.fixture.by_label("End point").unwrap();
    assert!(end.center().distance(c + egui::vec2(250.0, 0.0)) < 0.01);
    for i in 1..=4 {
        let at = s.fixture.by_label(&format!("Midpoint {i}")).unwrap().center();
        assert!((at.distance(c) - 180.0).abs() < 0.01, "midpoint sits 20 screen points inside the circle");
    }
}
#[trial]
fn angle_outer_endpoint_selects_last_stop_and_drag_subtracts_only_screen_offset() {
    let mut s = angle_shown(circle_style(), &[0.0, 1.0]);
    let end = s.fixture.by_label("End point").unwrap();
    s.fixture.click(&end).settle();
    assert_eq!(*s.selected.borrow(), Some(StopRef::Color(1)));
    s.fixture.advance(1.0).drag(&end, egui::vec2(0.0, -100.0)).settle();
    let v = s.value.borrow();
    assert!((angle(&v) - 21.801409).abs() < 0.001);
    assert!((length(&v) - (250.0_f64.hypot(100.0) - 50.0)).abs() < 0.001);
    assert_eq!(v.line.start, Point::new(400.0, 300.0));
    assert_eq!(s.commits.get(), 1, "only the drag commits");
}
#[trial]
fn angle_circle_clicks_insert_clockwise_foreground_stops_and_leave_interior_alone() {
    let mut s = angle_shown(circle_style(), &[0.0, 1.0]);
    let c = center(&s);
    s.fixture.click_at(c + egui::vec2(100.0, 0.0)).settle();
    assert_eq!(s.value.borrow().stops.color.len(), 2, "empty interior is canvas, not the circular row");
    for (delta, location) in [(egui::vec2(0.0, 198.0), 0.25), (egui::vec2(0.0, -202.0), 0.75)] {
        s.fixture.advance(1.0).click_at(c + delta).settle();
        let value = s.value.borrow();
        let added = value.stops.color.iter().find(|stop| (stop.location - location).abs() < 0.0001).unwrap();
        assert_eq!(added.color, Srgba::rgb(1.0, 0.0, 0.0));
    }
    assert_eq!(s.commits.get(), 2);
}
#[trial]
fn angle_stop_drag_tracks_the_angle_and_keyboard_turn_keeps_location_and_radius() {
    let mut s = angle_shown(circle_style(), &[0.0, 0.25, 1.0]);
    let stop = s.fixture.by_label("Color stop 2 of 3").unwrap();
    s.fixture.drag(&stop, egui::vec2(0.0, -400.0)).settle();
    assert!((s.value.borrow().stops.color[1].location - 0.75).abs() < 0.0001);
    let before = s.value.borrow().clone();
    s.fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let after = s.value.borrow();
    assert!((length(&after) - length(&before)).abs() < 0.001);
    assert_eq!(after.stops, before.stops);
    assert!((angle(&before) - angle(&after) - 1.0).abs() < 0.001);
}
#[trial]
fn non_angle_styles_keep_their_line_stop_positions() {
    use craft_draw::ui::gradient::GradientStyle;
    for style in [GradientStyle::Linear, GradientStyle::Radial, GradientStyle::Reflected, GradientStyle::Diamond] {
        let s = angle_shown(style, &[0.0, 0.5, 1.0]);
        let c = center(&s);
        assert!(s.fixture.by_label("Color stop 2 of 3").unwrap().center().distance(c + egui::vec2(100.0, 0.0)) < 0.01);
        assert!(s.fixture.by_label("End point").unwrap().center().distance(c + egui::vec2(200.0, 0.0)) < 0.01);
    }
}

#[trial]
fn angle_midpoint_drag_uses_clockwise_fraction_without_changing_radius() {
    let mut s = angle_shown(circle_style(), &[0.0, 1.0]);
    let midpoint = s.fixture.by_label("Midpoint 1").unwrap();
    let before = s.value.borrow().clone();
    assert!((midpoint.center().distance(center(&s)) - 180.0).abs() < 0.01);
    s.fixture.drag(&midpoint, egui::vec2(180.0, 180.0)).settle();
    let after = s.value.borrow();
    assert_eq!(after.line, before.line);
    assert!((after.stops.color[0].midpoint - 0.25).abs() < 0.0001);
    assert_eq!(s.commits.get(), 1);
}

/// Moves the actual inset midpoint through a sampled circle, retaining one pointer press.
/// Phases are unwrapped stop locations, so the oracle retains which turn the pointer is on.
fn drag_midpoint_phases(s: &mut AngleShown, index: usize, phases: &[f32], reverse: bool) {
    use craft_ui::testing::pointer;

    let before = s.value.borrow().clone();
    let before_commits = s.commits.get();
    let a = before.stops.color[index].location;
    let b = before.stops.color[index + 1].location;
    let midpoint = s.fixture.by_label(&format!("Midpoint {}", index + 1)).unwrap();
    let center = center(s);
    s.fixture.press(&midpoint).settle();
    let mut last = midpoint.center();
    for phase in phases {
        let angle = if reverse { 1.0 - phase } else { *phase } * std::f32::consts::TAU;
        let (sin, cos) = angle.sin_cos();
        last = center + egui::vec2(cos, sin) * 180.0;
        s.fixture.frame(vec![pointer::moved(last)]).settle();
        let after = s.value.borrow();
        let expected = ((phase - a) / (b - a)).clamp(0.05, 0.95);
        assert!(
            (after.stops.color[index].midpoint - expected).abs() < 0.0001,
            "reverse={reverse} phase={phase}: got {}, expected {expected}",
            after.stops.color[index].midpoint
        );
        assert_eq!(after.line, before.line, "a midpoint does not move the centre or endpoint");
        let mut expected_stops = before.stops.clone();
        expected_stops.color[index].midpoint = after.stops.color[index].midpoint;
        assert_eq!(after.stops, expected_stops, "other segment midpoints, stops, colours and tags stay unchanged");
        assert_eq!(s.commits.get(), before_commits, "the held drag has not committed");
    }
    s.fixture.release_at(last).settle();
    assert_eq!(s.commits.get(), before_commits + 1, "one pointer drag is one Commit");
}

#[trial]
fn angle_midpoints_cross_either_side_of_the_ray_without_jumping_segments() {
    for reverse in [false, true] {
        let mut last = angle_shown_with(circle_style(), &[0.0, 0.2, 0.8, 1.0], reverse);
        drag_midpoint_phases(&mut last, 2, &[0.94, 0.99, 1.01, 1.05, 0.98, 0.92], reverse);
        let mut first = angle_shown_with(circle_style(), &[0.0, 0.2, 0.8, 1.0], reverse);
        drag_midpoint_phases(&mut first, 0, &[0.06, 0.01, -0.01, -0.05, 0.02, 0.08], reverse);
    }
}

#[trial]
fn an_angle_midpoint_keeps_its_turn_through_a_full_circle_and_backtracking() {
    for reverse in [false, true] {
        let mut s = angle_shown_with(circle_style(), &[0.0, 1.0], reverse);
        drag_midpoint_phases(&mut s, 0, &[0.7, 0.9, 0.99, 1.01, 1.2, 1.6, 2.01, 1.8, 1.4, 1.02, 0.98, 0.8, 0.6, 0.9, 1.2, 1.6, 2.01], reverse);
        s.fixture.advance(1.0);
        drag_midpoint_phases(&mut s, 0, &[0.9, 0.8], reverse);
        assert_eq!(s.commits.get(), 2, "the next gesture starts from its own segment, not the previous turn");
    }
}

#[trial]
fn angle_midpoint_edits_within_adjacent_stops_keep_the_ordinary_fraction() {
    for reverse in [false, true] {
        let mut s = angle_shown_with(circle_style(), &[0.0, 0.2, 0.8, 1.0], reverse);
        drag_midpoint_phases(&mut s, 1, &[0.56, 0.62, 0.68, 0.56, 0.44], reverse);
    }
}

fn small_marker_shapes(fixture: &mut Fixture, at: Pos2) -> Vec<(f32, f32, Color32)> {
    fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| {
            let Shape::Circle(circle) = shape else { return None };
            (circle.center.distance(at) < 0.1 && circle.radius < 20.0 && circle.stroke.width > 0.0).then_some((
                circle.radius,
                circle.stroke.width,
                circle.stroke.color,
            ))
        })
        .collect()
}

#[trial]
fn angle_start_keyboard_focus_marks_the_center_without_picking_a_ring_stop() {
    for locations in [&[0.0, 0.5, 1.0][..], &[0.2, 0.8][..]] {
        let mut s = angle_shown(circle_style(), locations);
        let start = s.fixture.by_label("Start point").unwrap();
        let stop = s.fixture.by_label(&format!("Color stop 1 of {}", locations.len())).unwrap();
        let neutral = small_marker_shapes(&mut s.fixture, start.center());
        let ring = small_marker_shapes(&mut s.fixture, stop.center());
        assert!(!neutral.is_empty() && !ring.is_empty(), "both actual markers are painted");
        s.fixture.key(Key::Tab, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).key(Key::PageDown, Modifiers::NONE).settle();
        assert_eq!(s.fixture.tree().focused_key(), start.node);
        assert_eq!(*s.selected.borrow(), None);
        let focused = small_marker_shapes(&mut s.fixture, start.center());
        assert!(focused.iter().any(|shape| shape.0 > neutral.iter().map(|s| s.0).fold(0.0, f32::max)), "focus enlarges the center marker");
        assert_ne!(focused, neutral, "the actual center has a focus indicator");
        assert_eq!(small_marker_shapes(&mut s.fixture, stop.center()), ring, "Start does not focus a circular stop");
        assert_eq!(s.commits.get(), 0);
    }
}

#[trial]
fn angle_endpoint_selection_and_color_request_agree_with_duplicate_locations() {
    for (reverse, locations, index) in
        [(false, [0.0, 1.0, 1.0], 2), (true, [0.0, 0.0, 1.0], 0), (false, [0.2, 0.8, 0.8], 2), (true, [0.2, 0.2, 0.8], 0)]
    {
        let mut s = angle_shown_with(circle_style(), &locations, reverse);
        let end = s.fixture.by_label("End point").unwrap();
        s.fixture.click(&end).settle();
        assert_eq!(*s.selected.borrow(), Some(StopRef::Color(index)));
        s.fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(&*s.requested.borrow(), &[index]);
        assert_eq!(s.value.borrow().stops.color.len(), 3);
        assert_eq!(s.commits.get(), 0);
    }
}

#[trial]
fn angle_endpoint_press_and_double_press_target_interior_terminal_stops() {
    for reverse in [false, true] {
        let mut s = angle_shown_with(circle_style(), &[0.2, 0.5, 0.8], reverse);
        let before = s.value.borrow().clone();
        *s.selected.borrow_mut() = Some(StopRef::Color(1));
        let end = s.fixture.by_label("End point").unwrap();
        let index = if reverse { 0 } else { 2 };
        s.fixture.click(&end).settle();
        assert_eq!(*s.selected.borrow(), Some(StopRef::Color(index)), "press selects the stop the endpoint actually edits");
        assert!(s.requested.borrow().is_empty(), "one press only selects");
        s.fixture.press(&end).settle();
        assert_eq!(*s.selected.borrow(), Some(StopRef::Color(index)));
        assert_eq!(&*s.requested.borrow(), &[index], "the second press requests that same stop colour");
        s.fixture.release(&end).settle();
        assert_eq!(*s.value.borrow(), before, "requesting colour does not edit the gradient");
        assert_eq!(s.commits.get(), 0);
    }
}

#[trial]
fn angle_endpoint_keyboard_selection_matches_color_request_and_empty_stops_are_safe() {
    for reverse in [false, true] {
        for locations in [&[0.2, 0.5, 0.8][..], &[][..]] {
            let mut s = angle_shown_with(circle_style(), locations, reverse);
            let before = s.value.borrow().clone();
            let end = s.fixture.by_label("End point").unwrap();
            s.fixture.key(Key::Tab, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).key(Key::End, Modifiers::NONE).settle();
            assert_eq!(s.fixture.tree().focused_key(), end.node, "the keyboard reaches the actual endpoint");
            let expected = if locations.is_empty() { None } else { Some(if reverse { 0 } else { locations.len() - 1 }) };
            assert_eq!(*s.selected.borrow(), expected.map(StopRef::Color));
            s.fixture.key(Key::Enter, Modifiers::NONE).key(Key::Space, Modifiers::NONE).settle();
            let requests = expected.map_or_else(Vec::new, |index| vec![index, index]);
            assert_eq!(*s.requested.borrow(), requests);
            if expected.is_none() {
                s.fixture.click(&end).settle().press(&end).settle().release(&end).settle();
                assert_eq!(*s.selected.borrow(), None);
                assert!(s.requested.borrow().is_empty());
            }
            assert_eq!(*s.value.borrow(), before);
            assert_eq!(s.commits.get(), 0);
        }
    }
}

#[trial]
fn angle_stop_follows_the_outer_endpoint_across_the_seam_without_tearing_off() {
    for reverse in [false, true] {
        let mut s = angle_shown_with(circle_style(), &[0.0, 0.5, 1.0], reverse);
        let c = center(&s);
        let stop = s.fixture.by_label("Color stop 2 of 3").unwrap();
        let angle = 0.9996 * std::f32::consts::TAU;
        let near_seam = c + egui::vec2(angle.cos(), angle.sin()) * 200.0;
        s.fixture.drag_hold_at(stop.center(), near_seam - stop.center()).settle();
        let endpoint = c + egui::vec2(250.0, 0.0);
        s.fixture.frame(vec![egui::Event::PointerMoved(endpoint)]).settle();
        assert_eq!(s.value.borrow().stops.color.len(), 3, "following the displayed handle keeps the stop");
        s.fixture.release_at(endpoint).settle();
        let value = s.value.borrow();
        let at = if reverse { 0.0 } else { 1.0 };
        assert_eq!(value.stops.color.iter().filter(|stop| stop.location == at).count(), 2);
        let Some(StopRef::Color(index)) = *s.selected.borrow() else { panic!("the moved stop stays selected") };
        assert_eq!(value.stops.color[index].location, at);
        assert_eq!(s.commits.get(), 1);
    }
}

#[trial]
fn angle_outer_handle_keeps_the_existing_tear_off_limit_and_minimum_stop_count() {
    for (locations, remaining) in [(&[0.0, 0.5, 1.0][..], 2), (&[0.0, 1.0][..], 2)] {
        let mut s = angle_shown(circle_style(), locations);
        // Drag a real stop, not the higher-priority End handle.
        let stop = s.fixture.by_label("Color stop 1 of 2").or_else(|| s.fixture.by_label("Color stop 2 of 3")).unwrap();
        let to = center(&s) + egui::vec2(300.0, 0.0);
        s.fixture.drag_at(stop.center(), to - stop.center()).settle();
        assert_eq!(s.value.borrow().stops.color.len(), remaining);
        assert_eq!(s.commits.get(), 1);
    }
}

#[trial]
fn angle_zero_radius_keeps_the_endpoint_painted_and_center_draggable() {
    let mut s = angle_shown(circle_style(), &[]);
    let start = s.value.borrow().line.start;
    s.value.borrow_mut().line.end = start;
    s.fixture.settle();
    let c = center(&s);
    let end = s.fixture.by_label("End point").unwrap();
    assert!(end.center().distance(c + egui::vec2(50.0, 0.0)) < 0.01);
    assert!(
        s.fixture
            .frame_shapes()
            .into_iter()
            .any(|shape| matches!(shape, Shape::Circle(circle) if circle.center.distance(end.center()) < 0.01 && circle.radius > 0.0)),
        "the hit endpoint has a painted marker"
    );
    let start = s.fixture.by_label("Start point").unwrap();
    s.fixture.drag(&start, egui::vec2(0.0, 30.0)).settle();
    assert_eq!(s.value.borrow().line.start, Point::new(400.0, 330.0));
    assert_eq!(s.value.borrow().line.end, Point::new(400.0, 300.0));
    assert_eq!(s.commits.get(), 1, "the centre press must not be captured by End");
    s.fixture.advance(1.0).settle();
    let end = s.fixture.by_label("End point").unwrap();
    s.fixture.drag(&end, egui::vec2(20.0, 0.0)).settle();
    assert_eq!(s.value.borrow().line.start, Point::new(400.0, 330.0));
    assert_ne!(s.value.borrow().line.end, Point::new(400.0, 300.0));
    assert_eq!(s.commits.get(), 2);
}

#[trial]
fn angle_small_circle_midpoint_press_edits_the_midpoint_not_the_center() {
    for reverse in [false, true] {
        let mut s = angle_shown_with(circle_style(), &[0.0, 1.0], reverse);
        s.value.borrow_mut().line.end = Point::new(420.0, 300.0);
        s.fixture.settle();
        let before = s.value.borrow().clone();
        let c = center(&s);
        let midpoint = s.fixture.by_label("Midpoint 1").unwrap();
        assert!(midpoint.center().distance(c) > 10.5, "diamond centre is outside the Start hit disk");
        assert!(midpoint.center().distance(c) <= 20.0, "the inset stays inside the circle");
        diamond_outline(&mut s.fixture, midpoint.center());
        s.fixture.drag_at(midpoint.center(), c + egui::vec2(0.0, 20.0) - midpoint.center()).settle();
        let after = s.value.borrow();
        assert_eq!(after.line, before.line, "the actual pointer must not drag Start");
        assert!((after.stops.color[0].midpoint - if reverse { 0.75 } else { 0.25 }).abs() < 0.01);
        assert_eq!(*s.selected.borrow(), Some(StopRef::Midpoint(StopRow::Color, 0)));
        assert_eq!(s.commits.get(), 1);
    }
}
