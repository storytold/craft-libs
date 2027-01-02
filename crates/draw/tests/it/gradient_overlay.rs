//! `GradientOverlay` and the gradient line geometry, through the public API.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
use craft_color_ui::ui::gradient::{ColorStop, GradientStops, StopRef, StopRow};
use craft_draw::ui::gradient::gradient_line::{GradientLine, LineGradient, LinePart, at, midpoint_location};
use craft_draw::ui::gradient::gradient_overlay::GradientLineDraw;
use craft_draw::ui::gradient::{GradientOverlay, GradientStyle};
use craft_theme::Srgba;
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::epaint::ColorMode;
use egui::{Color32, Key, Modifiers, Pos2, Rect, Shape, Vec2, vec2};

fn black() -> Srgba {
    Srgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }
}

fn gradient() -> LineGradient {
    LineGradient::new(
        GradientLine::new(Point::new(20.0, 100.0), Point::new(220.0, 100.0)),
        GradientStops::new(vec![ColorStop::new(0.0, black()), ColorStop::new(0.5, black()), ColorStop::new(1.0, black())]),
    )
}

#[trial]
fn a_midpoint_diamond_sits_where_the_two_colors_mix_half_and_half() {
    for (stored, share) in [(0.25, 0.25), (0.0, 0.01), (1.0, 0.99), (f32::NAN, 0.5)] {
        let stops = GradientStops::new(vec![ColorStop::new(0.0, black()).with_midpoint(stored), ColorStop::new(1.0, black())]);
        assert_eq!(midpoint_location(&stops, 0), Some(share), "stored {stored}");
    }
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
    /// How many times the overlay asked for the gradient's removal.
    deleted: Rc<RefCell<usize>>,
    drawn: Rc<RefCell<Vec<GradientLineDraw>>>,
    draw_parts: Rc<RefCell<Vec<Option<LinePart>>>>,
    camera: Rc<Cell<(egui::Vec2, f64)>>,
    last_view: Rc<Cell<Option<CanvasView>>>,
}

fn shown() -> Shown {
    shown_with(gradient(), None, false)
}

fn shown_with(initial: LineGradient, tear_off_distance: Option<f32>, arrows_turn: bool) -> Shown {
    shown_full(initial, tear_off_distance, arrows_turn, false, GradientStyle::Linear, false)
}

/// The overlay over [`gradient`], with or without `arrows_turn` and `shift_draws_line`.
fn shown_options(arrows_turn: bool, shift_draws_line: bool) -> Shown {
    shown_full(gradient(), None, arrows_turn, shift_draws_line, GradientStyle::Linear, false)
}

/// The overlay in `style`, with or without `arrows_turn` and the elliptical controls; with them, over a 200 pt
/// radius centred at (400, 300) in an 800 x 600 room.
fn shown_styled(arrows_turn: bool, style: GradientStyle, elliptical: bool) -> Shown {
    let mut initial = gradient();
    if elliptical {
        initial.line = GradientLine::new(Point::new(400.0, 300.0), Point::new(600.0, 300.0));
    }
    shown_full(initial, None, arrows_turn, false, style, elliptical)
}

fn shown_full(
    initial: LineGradient,
    tear_off_distance: Option<f32>,
    arrows_turn: bool,
    shift_draws_line: bool,
    style: GradientStyle,
    elliptical: bool,
) -> Shown {
    let value = Rc::new(RefCell::new(initial));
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
    let deleted = Rc::new(RefCell::new(0));
    let removed = Rc::clone(&deleted);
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
            let mut overlay = GradientOverlay::new("Gradient", Bind::bound(&mut *value))
                .style(style)
                .shared_selection(Bind::bound(&mut *selection))
                .read_only(locked.get());
            if arrows_turn {
                overlay = overlay.arrows_turn();
            }
            if let Some(distance) = tear_off_distance {
                overlay = overlay.tear_off_distance(distance);
            }
            if shift_draws_line {
                overlay = overlay.shift_draws_line();
            }
            if elliptical {
                overlay = overlay.elliptical();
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
            *removed.borrow_mut() += usize::from(out.delete_requested);
            out
        });
    });
    if elliptical {
        fixture.room(egui::vec2(800.0, 600.0));
    }
    fixture.settle();
    Shown { fixture, value, selected, requested, ended, read_only, deleted, drawn, draw_parts, camera, last_view }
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
        let mut s = shown_with(initial.clone(), Some(100.0), false);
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
    let mut minimum = shown_with(initial, Some(100.0), false);
    let stop = minimum.fixture.by_label("Color stop 1 of 2").expect("the interior stop");
    minimum.fixture.drag(&stop, egui::vec2(0.0, 101.0)).settle();
    assert_eq!(minimum.value.borrow().stops.color.len(), 2);
}

/// A zero, negative, NaN or infinite override falls back to the default tear-off: a stop dragged just inside it stays,
/// one dragged just past it tears off, so no invalid value disables tear-off or tears every stop off.
#[trial]
fn an_invalid_tear_off_distance_falls_back_to_the_default() {
    for distance in [0.0, -100.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for (delta, left) in [(egui::vec2(0.0, 35.0), 3), (egui::vec2(0.0, 37.0), 2)] {
            let mut s = shown_with(gradient(), Some(distance), false);
            let stop = s.fixture.by_label("Color stop 2 of 3").expect("the middle stop");
            s.fixture.drag(&stop, delta).settle();
            assert_eq!(s.value.borrow().stops.color.len(), left, "override {distance}, drag {delta:?}");
        }
    }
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
    let mut s = shown_with(empty, None, false);
    for label in ["Start point", "End point"] {
        let end = s.fixture.by_label(label).expect("the overlay shows its ends as parts");
        s.fixture.click(&end).settle();
        s.fixture.key(Key::Delete, Modifiers::NONE).settle();
        assert_eq!(*s.deleted.borrow(), 0, "Delete on the {label} with no stops asks for no removal");
        s.fixture.advance(1.0);
    }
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

#[trial]
fn elliptical_radial_and_diamond_drags_keep_the_main_radius_and_commit_once() {
    for style in [GradientStyle::Radial, GradientStyle::Diamond] {
        for (vertical, expected) in [(49.0, 200.0 / 151.0), (100.0, 2.0), (195.0, 20.0), (-50.0, 1.0)] {
            let mut s = shown_styled(false, style, true);
            *s.selected.borrow_mut() = Some(StopRef::Color(1));
            s.fixture.settle();
            let base = s.value.borrow().clone();
            let handle = s.fixture.by_label("Elliptical ratio").expect("the radius handle is accessible");
            let start = s.fixture.by_label("Start point").unwrap().center();
            let end = s.fixture.by_label("End point").unwrap().center();
            let axis = end - start;
            assert!(handle.center().distance(start + egui::vec2(axis.y, -axis.x)) < 1.0, "handle is counter-clockwise from the endpoint");
            s.fixture.drag(&handle, egui::vec2(0.0, vertical)).settle();
            let after = s.value.borrow();
            assert!((after.aspect_ratio - expected).abs() < 1e-4, "{style:?}: {after:?}");
            assert_eq!(after.line, base.line, "the main radius and centre stay fixed");
            assert_eq!(after.stops, base.stops, "the palette does not change");
            assert_eq!(*s.selected.borrow(), None, "a ratio drag deselects a stop");
            assert_eq!(s.ended.borrow().0, 1, "one Commit even when the outward drag leaves ratio 1");
        }
    }
}

#[trial]
fn elliptical_handle_is_opt_in_style_scoped_and_read_only() {
    for style in [GradientStyle::Linear, GradientStyle::Angle, GradientStyle::Reflected] {
        let s = shown_styled(false, style, true);
        assert!(s.fixture.by_label("Elliptical ratio").is_none(), "{style:?} keeps its existing parts");
    }
    let legacy = shown_styled(false, GradientStyle::Radial, false);
    assert!(legacy.fixture.by_label("Elliptical ratio").is_none(), "other hosts retain the old radial overlay");
    let mut s = shown_styled(false, GradientStyle::Radial, true);
    s.read_only.set(true);
    s.fixture.settle();
    let before = s.value.borrow().clone();
    let handle = s.fixture.by_label("Elliptical ratio").unwrap();
    s.fixture.drag(&handle, egui::vec2(0.0, 100.0)).settle();
    assert_eq!(*s.value.borrow(), before);
    assert_eq!(s.ended.borrow().0, 0);
}

#[trial]
fn elliptical_ratio_keyboard_edit_uses_real_focus_without_turning_the_radius() {
    let mut s = shown_styled(true, GradientStyle::Radial, true);
    focus_line(&mut s);
    s.fixture.key(Key::End, Modifiers::NONE).settle();
    let handle = s.fixture.by_label("Elliptical ratio").unwrap();
    assert_eq!(s.fixture.tree().focused_key(), handle.node);
    let before = s.value.borrow().line;
    s.fixture.key(Key::ArrowRight, Modifiers::SHIFT).settle();
    assert_eq!(s.value.borrow().aspect_ratio, 2.0);
    assert_eq!(s.value.borrow().line, before, "the rotation opt-in does not repurpose the ratio handle's keys");
    assert_eq!(*s.ended.borrow(), (1, 0));
}

#[trial]
fn an_unchanged_host_nan_ratio_does_not_create_idle_sets_or_block_endpoint_keys() {
    for elliptical in [false, true] {
        let mut s = shown_styled(false, GradientStyle::Radial, elliptical);
        s.value.borrow_mut().aspect_ratio = f32::NAN;
        let bits = s.value.borrow().aspect_ratio.to_bits();
        focus_line(&mut s);
        for _ in 0..3 {
            s.fixture.frame(vec![]).settle();
        }
        assert_eq!(s.ended.borrow().0, 0, "focused idle frames must not Set a host's NaN");
        assert_eq!(s.value.borrow().aspect_ratio.to_bits(), bits);
        let before = s.value.borrow().clone();
        // Page Down from the line reaches the start handle through real roving focus.
        s.fixture.key(Key::PageDown, Modifiers::NONE).settle();
        let start = s.fixture.by_label("Start point").unwrap();
        assert_eq!(s.fixture.tree().focused_key(), start.node);
        s.fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
        assert_eq!(s.value.borrow().line.start.x, before.line.start.x + 1.0);
        assert_eq!(s.value.borrow().line.start.y, before.line.start.y);
        assert_eq!(s.value.borrow().line.end, before.line.end);
        assert_eq!(s.value.borrow().stops, before.stops);
        assert_eq!(s.value.borrow().aspect_ratio.to_bits(), bits, "unrelated endpoint editing keeps host metadata");
        assert_eq!(s.ended.borrow().0, 1, "the real endpoint key still makes exactly one Set");
        s.fixture.frame(vec![]).settle();
        assert_eq!(s.ended.borrow().0, 1, "returning to idle adds no edits");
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

/// The measured hit zones, through what a press takes.
///
/// `Zones` shows the overlay in a canvas whose view the trial reads, so a trial presses at a screen point given as a
/// document point of the line plus a screen offset. The part a press takes is the overlay's `hovered` output: the arena
/// resolves hover to the shape a press at the pointer would go to.
struct Zones {
    fixture: Fixture,
    line: GradientLine,
    view: Rc<RefCell<Option<CanvasView>>>,
    hovered: Rc<RefCell<Option<LinePart>>>,
}

/// The line the zone trials draw: 240 document points, upright, in a 600 by 500 room.
fn flat() -> GradientLine {
    GradientLine::new(Point::new(60.0, 200.0), Point::new(300.0, 200.0))
}

/// `flat` run the other way: its start at the right.
fn flat_backwards() -> GradientLine {
    GradientLine::new(Point::new(300.0, 200.0), Point::new(60.0, 200.0))
}

/// An overlay of `line` at zoom `zoom` with three stops and their centred midpoints.
fn zones(line: GradientLine, zoom: f64) -> Zones {
    zones_with(line, zoom, GradientStops::new(vec![ColorStop::new(0.0, black()), ColorStop::new(0.5, black()), ColorStop::new(1.0, black())]))
}

/// An overlay of `line` at zoom `zoom` with `stops`.
fn zones_with(line: GradientLine, zoom: f64, stops: GradientStops) -> Zones {
    let value = Rc::new(RefCell::new(LineGradient::new(line, stops)));
    let view: Rc<RefCell<Option<CanvasView>>> = Rc::default();
    let hovered = Rc::new(RefCell::new(None));
    let (held, seen, hover) = (Rc::clone(&value), Rc::clone(&view), Rc::clone(&hovered));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), zoom);
        *seen.borrow_mut() = Some(view);
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let mut value = held.borrow_mut();
            let out = GradientOverlay::new("Gradient", Bind::bound(&mut value)).show_at(ui, body.rect);
            *hover.borrow_mut() = out.hovered;
            out
        });
    });
    fixture.room(vec2(600.0, 500.0));
    fixture.settle();
    Zones { fixture, line, view, hovered }
}

impl Zones {
    /// The document point at location `t` on the trial's line.
    fn at(&self, t: f32) -> Point {
        at(&self.line, t, false)
    }

    /// The part a press at the document point `p` moved by the screen points `by` takes: `None` when the press is the
    /// canvas tool's and no part of the overlay.
    fn press(&mut self, p: Point, by: Vec2) -> Option<LinePart> {
        let at = self.view.borrow().expect("a pass showed the canvas view").to_screen(p) + by;
        self.fixture.frame(vec![pointer::moved(at)]).frame(Vec::new());
        *self.hovered.borrow()
    }

    /// What the last frame painted, clip included.
    fn painted(&mut self) -> Vec<egui::Shape> {
        self.fixture.frame_shapes()
    }
}

/// The bounds of `points`, as a closed line paints them.
fn bounds_of(points: &[Pos2]) -> Rect {
    points.iter().fold(Rect::NOTHING, |bounds, point| bounds.union(Rect::from_min_max(*point, *point)))
}

/// The end handle takes a press 22 screen px from its point, in either direction, and lets it go at 23.
#[trial]
fn the_end_handle_reaches_22_px_and_no_farther() {
    let mut z = zones(flat(), 1.0);
    let end = z.at(1.0);
    assert_eq!(z.press(end, vec2(22.0, 0.0)), Some(LinePart::End), "out along the line");
    assert_eq!(z.press(end, vec2(0.0, -22.0)), Some(LinePart::End), "across the line");
    assert_eq!(z.press(end, vec2(23.0, 0.0)), None, "23 px is the canvas's, not the handle's");
    assert_eq!(z.press(end, vec2(0.0, -23.0)), None, "nor is it across the line");
}

/// The start handle keeps the reach it has today and the zones stay screen-sized, not document-sized, at every zoom.
#[trial]
fn the_start_handle_keeps_todays_reach_at_every_zoom() {
    // At 200 % the same document line would run off the room, so the zoomed trial draws a half as long one: what
    // matters is the distance on screen.
    for (zoom, line) in [(1.0, flat()), (2.0, GradientLine::new(Point::new(240.0, 250.0), Point::new(360.0, 250.0)))] {
        let mut z = zones(line, zoom);
        let start = z.at(0.0);
        assert_eq!(z.press(start, vec2(-10.0, 0.0)), Some(LinePart::Start), "zoom {zoom}: a press inside today's start zone is the start's");
        assert_eq!(
            z.press(start, vec2(-12.0, 0.0)),
            None,
            "zoom {zoom}: 12 px is past the start's own reach and past the reach of the stop sitting on it: today's, not a grown zone"
        );
        let end = z.at(1.0);
        assert_eq!(z.press(end, vec2(22.0, 0.0)), Some(LinePart::End), "zoom {zoom}: the measured end reach is screen points at any zoom");
        assert_eq!(z.press(end, vec2(23.0, 0.0)), None, "zoom {zoom}: and stays screen points at a zoomed view");
    }
}

/// Measured consequence, not a bug fixed here: the zones are screen points, so at a zoom below 1 the 22 px stop disc
/// shadows part of a midpoint's diamond on a short line. A 300 document px line at zoom 0.25 is 75 screen px: the
/// free stop sits 18.75 screen px along from the t=0.25 midpoint, and presses inside that diamond at (9,-18) and
/// (8,-18) resolve Stop(1), not Midpoint. At zoom 1 the (8,-18) press is the midpoint's. The ticket's box 4 says
/// other zooms keep today's behaviour; this pins what today looks like once the zones are screen-sized.
#[trial]
fn at_zoom_0_25_the_stop_disc_shadows_part_of_a_midpoint_diamond_on_a_short_line() {
    let short = GradientLine::new(Point::new(150.0, 250.0), Point::new(450.0, 250.0));
    let mut z = zones(short, 0.25);
    let mid = z.at(0.25);
    assert_eq!(
        z.press(mid, vec2(9.0, -18.0)),
        Some(LinePart::Stop(1)),
        "the reviewer's press: the stop's 22 px disc covers the diamond's outer corner"
    );
    assert_eq!(z.press(mid, vec2(8.0, -18.0)), Some(LinePart::Stop(1)), "and the shadow reaches into the diamond's widest row");
    let mut z = zones(short, 1.0);
    let mid = z.at(0.25);
    assert_eq!(
        z.press(mid, vec2(8.0, -18.0)),
        Some(LinePart::Midpoint(0)),
        "at zoom 1 that press is the midpoint's: the shadow is the zoom, not the shape"
    );
}

/// A colour stop no end sits on takes a press 22 screen px around it, along the line and across it.
#[trial]
fn a_colour_stop_reaches_22_px_along_and_across_the_line() {
    let mut z = zones(flat(), 1.0);
    let stop = z.at(0.5);
    assert_eq!(z.press(stop, vec2(0.0, -22.0)), Some(LinePart::Stop(1)), "across the line");
    assert_eq!(z.press(stop, vec2(22.0, 0.0)), Some(LinePart::Stop(1)), "along the line, where the line band reaches too");
    assert_eq!(z.press(stop, vec2(0.0, -23.0)), None, "and no farther across");
    assert_eq!(z.press(stop, vec2(23.0, 0.0)), Some(LinePart::Line), "farther along the line the press is the line's");
}

/// The 22 px stop zone is for a colour stop not at an end. A stop that sits on the start or the end point keeps its
/// previous, theme marker reach: a press in the ring between the start handle's reach and 22 px out from the start
/// takes nothing, and near the end only the measured end zone takes. A stop in the middle of the line keeps 22 px.
#[trial]
fn a_stop_sitting_on_an_end_keeps_its_old_reach() {
    let mut z = zones(flat(), 1.0);
    let start = z.at(0.0);
    assert_eq!(z.press(start, vec2(-10.0, 0.0)), Some(LinePart::Start), "inside the start's own reach is the start's");
    assert_eq!(z.press(start, vec2(-12.0, 0.0)), None, "12 px out from the start, past its reach: its stop on the point does not widen it");
    assert_eq!(z.press(start, vec2(-20.0, 0.0)), None, "20 px out, inside what a free stop's 22 px zone would cover, stays the canvas's");
    assert_eq!(z.press(start, vec2(0.0, -15.0)), None, "and the stop on the start does not reach across the line either");
    let end = z.at(1.0);
    assert_eq!(z.press(end, vec2(22.0, 0.0)), Some(LinePart::End), "near the end it is the end's own measured zone that takes, not the stop on it");
    assert_eq!(z.press(end, vec2(23.0, 0.0)), None, "and nothing of the overlay reaches past that zone");
    let stop = z.at(0.5);
    assert_eq!(z.press(stop, vec2(0.0, -22.0)), Some(LinePart::Stop(1)), "a stop in the middle of the line still takes 22 px across");
    assert_eq!(z.press(stop, vec2(22.0, 0.0)), Some(LinePart::Stop(1)), "and 22 px along the line");
}

/// The line takes a press within 7 screen px of it between the handle zones, on either side.
#[trial]
fn the_line_band_reaches_7_px_across_the_line() {
    let mut z = zones(flat(), 1.0);
    let bare = z.at(0.375);
    assert_eq!(z.press(bare, vec2(0.0, -7.0)), Some(LinePart::Line), "above");
    assert_eq!(z.press(bare, vec2(0.0, 7.0)), Some(LinePart::Line), "below");
    assert_eq!(z.press(bare, vec2(0.0, -8.0)), None, "8 px is neither the line nor a stop");
}

/// A midpoint's zone is a diamond 18 screen px off a horizontal line, on the side facing the top of the screen,
/// whichever way the line runs.
#[trial]
fn a_midpoint_takes_a_press_in_the_diamond_above_a_horizontal_line() {
    for line in [flat(), flat_backwards()] {
        let mut z = zones(line, 1.0);
        let mid = z.at(0.25);
        assert_eq!(z.press(mid, vec2(0.0, -10.5)), Some(LinePart::Midpoint(0)), "at the near tip");
        assert_eq!(z.press(mid, vec2(0.0, -9.5)), None, "short of the near tip there is no midpoint");
        assert_eq!(z.press(mid, vec2(0.0, -29.5)), Some(LinePart::Midpoint(0)), "at the far tip");
        assert_eq!(z.press(mid, vec2(0.0, -30.5)), None, "past the far tip there is no midpoint");
        assert_eq!(z.press(mid, vec2(8.0, -18.0)), Some(LinePart::Midpoint(0)), "8 px along the line at its widest");
        assert_eq!(z.press(mid, vec2(10.0, -18.0)), None, "10 px along the line is outside the diamond");
        assert_eq!(z.press(mid, vec2(0.0, 18.0)), None, "the side away from the top of the screen has no diamond");
    }
}

/// The diamond stands left of a vertical line drawn top to bottom.
#[trial]
fn a_midpoint_takes_a_press_in_the_diamond_left_of_a_vertical_line() {
    let line = GradientLine::new(Point::new(300.0, 80.0), Point::new(300.0, 320.0));
    let mut z = zones(line, 1.0);
    let mid = z.at(0.25);
    assert_eq!(z.press(mid, vec2(-18.0, 0.0)), Some(LinePart::Midpoint(0)), "left of the line is the side facing its top");
    assert_eq!(z.press(mid, vec2(-9.5, 0.0)), None, "short of the near tip");
    assert_eq!(z.press(mid, vec2(18.0, 0.0)), None, "right of the line there is no diamond");
}

/// A deliberate tie, not an accident: with the perpendicular exactly horizontal the rule takes the left, so an
/// exactly vertical line puts its midpoint diamond LEFT even though the perpendicular faces neither the top nor the
/// bottom. Pinned so a later change cannot silently move it.
#[trial]
fn an_exactly_vertical_line_ties_its_midpoint_diamond_to_the_left() {
    let line = GradientLine::new(Point::new(300.0, 80.0), Point::new(300.0, 320.0));
    let mut z = zones(line, 1.0);
    let mid = z.at(0.25);
    assert_eq!(z.press(mid, vec2(-18.0, 0.0)), Some(LinePart::Midpoint(0)), "the tie side is the left");
    assert_eq!(z.press(mid, vec2(18.0, 0.0)), None, "and not the right");
}

/// Away from the tie, the perpendicular faces the top of the screen: an exactly vertical line tilted by 0.01 px
/// puts its diamond on whichever side faces the top, so the tilt's side, not the left, wins. Pinned next to the
/// tie above so the two cannot be confused.
#[trial]
fn a_near_vertical_line_puts_its_midpoint_diamond_on_the_top_facing_side() {
    for tilt in [0.01, -0.01] {
        let line = GradientLine::new(Point::new(300.0, 80.0), Point::new(300.0 + tilt, 320.0));
        let mut z = zones(line, 1.0);
        let mid = z.at(0.25);
        // For a line drawn top to bottom the top-facing perpendicular leans to the tilt's side: up = (unit.y, -unit.x)
        // with unit.x of the same sign as the tilt, no flip.
        let side = if tilt > 0.0 { 18.0 } else { -18.0 };
        assert_eq!(z.press(mid, vec2(side, 0.0)), Some(LinePart::Midpoint(0)), "tilt {tilt}: the diamond is on the top-facing side");
        assert_eq!(z.press(mid, vec2(-side, 0.0)), None, "tilt {tilt}: the other side has no diamond");
    }
}

/// The diamond stands to the upper right of a 45 degree line running from the top left to the bottom right.
#[trial]
fn a_midpoint_takes_a_press_in_the_diamond_right_of_a_turned_line() {
    let line = GradientLine::new(Point::new(60.0, 60.0), Point::new(240.0, 240.0));
    let mut z = zones(line, 1.0);
    let mid = z.at(0.25);
    let off = 18.0 / 2.0f32.sqrt();
    assert_eq!(z.press(mid, vec2(off, -off)), Some(LinePart::Midpoint(0)), "to the upper right is the side facing the top");
    assert_eq!(z.press(mid, vec2(-off, off)), None, "to the lower left there is no diamond");
}

/// The midpoint's diamond is painted where it is hit: wholly on the screen-top side of the line, about 18 px off it,
/// and as large as its zone.
#[trial]
fn the_midpoint_diamond_is_painted_off_the_line_it_stands_on() {
    let mut z = zones(flat(), 1.0);
    let line_y = z.view.borrow().expect("a pass showed the canvas view").to_screen(z.at(0.0)).y;
    let diamonds: Vec<Rect> = z
        .painted()
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Path(path) if path.closed && path.points.len() == 4 => Some(bounds_of(&path.points)),
            _ => None,
        })
        .collect();
    assert_eq!(diamonds.len(), 2, "the overlay paints one diamond per midpoint");
    for diamond in diamonds {
        assert!(diamond.max.y < line_y, "the diamond is painted clear of the line, at y {} against the line's {line_y}", diamond.max.y);
        let off = line_y - diamond.center().y;
        assert!((15.0..=25.0).contains(&off), "its centre stands {off} px off the line, about the 18 px it is hit at");
        assert!(diamond.width() >= 16.0 && diamond.height() >= 18.0, "the painted diamond is as large as the zone it is hit in");
    }
}

/// The fill of the first midpoint diamond in `shapes`: the mesh painted right before the diamond's closed outline.
fn first_diamond_fill(shapes: &[Shape]) -> Color32 {
    shapes
        .windows(2)
        .find_map(|pair| match pair {
            [Shape::Mesh(fill), Shape::Path(edge)] if edge.closed && edge.points.len() == 4 => fill.vertices.first().map(|v| v.color),
            _ => None,
        })
        .expect("the overlay paints a filled midpoint diamond")
}

/// A midpoint diamond shows hover and press like the other handles do, instead of staying one colour.
#[trial]
fn a_midpoint_diamond_fill_follows_hover_and_press() {
    let mut z = zones(flat(), 1.0);
    let rest = first_diamond_fill(&z.painted());
    let at = z.view.borrow().expect("a pass showed the canvas view").to_screen(z.at(0.25)) + vec2(0.0, -18.0);
    z.fixture.frame(vec![pointer::moved(at)]).frame(Vec::new());
    assert_eq!(*z.hovered.borrow(), Some(LinePart::Midpoint(0)));
    let hover = first_diamond_fill(&z.painted());
    assert_ne!(hover, rest, "hovering the midpoint changes its fill");
    z.fixture.frame(vec![pointer::press(at)]).frame(Vec::new());
    let pressed = first_diamond_fill(&z.painted());
    assert_ne!(pressed, rest, "pressing the midpoint changes its fill");
    assert_ne!(pressed, hover, "pressing looks different from hovering");
}

/// Where zones overlap the press still goes to the end, then the start, then a stop, then a midpoint, then the line.
#[trial]
fn an_overlapping_press_still_goes_to_the_end_then_the_start_then_a_stop_then_a_midpoint() {
    let mut z = zones(flat(), 1.0);
    assert_eq!(z.press(z.at(1.0), Vec2::ZERO), Some(LinePart::End), "the end, where its stop, the line and it all reach");
    assert_eq!(z.press(z.at(0.0), Vec2::ZERO), Some(LinePart::Start), "the start, where its stop and it all reach");
    assert_eq!(z.press(z.at(0.375), Vec2::ZERO), Some(LinePart::Line), "the line where only it reaches");
    assert_eq!(z.press(z.at(0.25), Vec2::ZERO), Some(LinePart::Line), "on the line, where its midpoint's diamond stands beside it");
    // A midpoint pushed up close to the free stop at half the line: its diamond lies inside that stop's zone, and the
    // stop keeps the press. (A stop sitting on the start keeps its old reach, so it is not the one to pin this with.)
    let near = GradientStops::new(vec![ColorStop::new(0.0, black()), ColorStop::new(0.5, black()).with_midpoint(0.05), ColorStop::new(1.0, black())]);
    let mut z = zones_with(flat(), 1.0, near);
    assert_eq!(z.press(z.at(0.5125), vec2(0.0, -18.0)), Some(LinePart::Stop(1)), "the stop keeps a press its neighbour's diamond also covers");
}

/// A line with no length on screen keeps taking presses: it has no side facing the top, so its midpoint diamond stands
/// above it, and nothing panics.
#[trial]
fn a_line_that_is_one_point_still_takes_its_presses() {
    let point = GradientLine::new(Point::new(200.0, 200.0), Point::new(200.0, 200.0));
    let mut z = zones(point, 1.0);
    assert_eq!(z.press(point.start, Vec2::ZERO), Some(LinePart::End), "its handles still take the point");
    let above = z.press(point.start, vec2(0.0, -24.0));
    assert!(matches!(above, Some(LinePart::Midpoint(_))), "and a press above the point is some midpoint's: {above:?}");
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
    let mut s = shown_with(gradient(), None, true);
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
    let mut s = shown_with(gradient(), None, true);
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
    let mut s = shown_with(gradient(), None, true);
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
    let mut s = shown_with(gradient(), None, true);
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
    let mut s = shown_with(gradient(), None, true);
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

#[trial]
fn an_arrow_moves_a_midpoint_stored_on_its_stop_from_where_its_diamond_shows() {
    let mut start = gradient();
    start.stops.color[0].midpoint = 0.0;
    let mut s = shown_with(start, None, false);
    s.fixture.key(Key::Tab, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).settle();
    for _ in 0..4 {
        if *s.selected.borrow() == Some(StopRef::Midpoint(StopRow::Color, 0)) {
            break;
        }
        s.fixture.key(Key::PageDown, Modifiers::NONE).settle();
    }
    s.fixture.key(Key::ArrowRight, Modifiers::SHIFT).settle();
    let stored = s.value.borrow().stops.color[0].midpoint;
    assert!((stored - 0.11).abs() < 1e-6, "Shift+Right moves the diamond from 1% to 11%, got {stored}");
}

/// The rules hold a midpoint to 5% at the least, which is right of a diamond drawn at 1%.
#[trial]
fn a_left_arrow_leaves_a_midpoint_below_its_range_where_it_is() {
    let mut start = gradient();
    start.stops.color[0].midpoint = 0.0;
    let mut s = shown_with(start, None, false);
    s.fixture.key(Key::Tab, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).settle();
    for _ in 0..4 {
        if *s.selected.borrow() == Some(StopRef::Midpoint(StopRow::Color, 0)) {
            break;
        }
        s.fixture.key(Key::PageDown, Modifiers::NONE).settle();
    }
    assert_eq!(*s.selected.borrow(), Some(StopRef::Midpoint(StopRow::Color, 0)));
    s.fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
    assert_eq!(s.value.borrow().stops.color[0].midpoint, 0.0);
    s.fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(s.value.borrow().stops.color[0].midpoint, 0.05, "the other way brings it into the range");
}

/// The overlay of [`flat`] at zoom 1 with an added colour, for the add band's trials: what it holds, what it selected,
/// how many edits it ended and whether the canvas under it took a drag.
struct Adds {
    fixture: Fixture,
    view: Rc<RefCell<Option<CanvasView>>>,
    value: Rc<RefCell<LineGradient>>,
    selected: Rc<RefCell<Option<StopRef>>>,
    ended: Rc<Cell<usize>>,
    canvas_dragged: Rc<Cell<bool>>,
}

fn red() -> Srgba {
    Srgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }
}

fn adds() -> Adds {
    let value = Rc::new(RefCell::new(LineGradient::new(
        flat(),
        GradientStops::new(vec![ColorStop::new(0.0, black()), ColorStop::new(0.5, black()), ColorStop::new(1.0, black())]),
    )));
    let view: Rc<RefCell<Option<CanvasView>>> = Rc::default();
    let selected = Rc::new(RefCell::new(None));
    let ended = Rc::new(Cell::new(0));
    let canvas_dragged = Rc::new(Cell::new(false));
    let (held, seen, chosen, edits, dragged) =
        (Rc::clone(&value), Rc::clone(&view), Rc::clone(&selected), Rc::clone(&ended), Rc::clone(&canvas_dragged));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        *seen.borrow_mut() = Some(view);
        let shown = Canvas::new("Document").view(view).show(ui, |ui, body| {
            let mut value = held.borrow_mut();
            let mut selection = chosen.borrow_mut();
            let out = GradientOverlay::new("Gradient", Bind::bound(&mut *value))
                .shared_selection(Bind::bound(&mut *selection))
                .added_color(red())
                .show_at(ui, body.rect);
            edits.set(edits.get() + usize::from(out.edit.events.ended().is_some()));
            out
        });
        if shown.output.press.phase.is_drag() {
            dragged.set(true);
        }
    });
    fixture.room(vec2(600.0, 500.0));
    fixture.settle();
    Adds { fixture, view, value, selected, ended, canvas_dragged }
}

impl Adds {
    /// The screen point at location `t` on the line, moved by the screen points `by`.
    fn screen(&self, t: f32, by: Vec2) -> Pos2 {
        self.view.borrow().expect("a pass showed the canvas view").to_screen(at(&flat(), t, false)) + by
    }
}

/// A click 15 px beside the line, above or below, adds one stop at the click's projection onto the line, in the added
/// colour, selected, as one edit.
#[trial]
fn a_click_beside_the_line_adds_a_stop_in_the_added_colour_at_its_projection() {
    let mut a = adds();
    let above = a.screen(0.35, vec2(0.0, -15.0));
    a.fixture.click_at(above).settle();
    let value = a.value.borrow().clone();
    assert_eq!(value.stops.color.len(), 4, "the click above the line added a stop");
    let added = value.stops.color.iter().position(|s| (s.location - 0.35).abs() < 1e-4).expect("at the click's projection");
    assert_eq!(value.stops.color[added].color, red(), "in the added colour");
    assert_eq!(*a.selected.borrow(), Some(StopRef::Color(added)), "and selected");
    assert_eq!(a.ended.get(), 1, "as one edit");

    let below = a.screen(0.7, vec2(0.0, 20.0));
    a.fixture.advance(1.0).click_at(below).settle();
    let value = a.value.borrow().clone();
    assert_eq!(value.stops.color.len(), 5, "a click below the line adds one too");
    assert!(value.stops.color.iter().any(|s| (s.location - 0.7).abs() < 1e-4 && s.color == red()));
}

/// A click on the line itself, or past the band, adds nothing and ends no edit.
#[trial]
fn a_click_on_the_line_or_past_the_band_adds_nothing() {
    let mut a = adds();
    let before = a.value.borrow().clone();
    let on_line = a.screen(0.375, Vec2::ZERO);
    a.fixture.click_at(on_line).settle();
    let past = a.screen(0.35, vec2(0.0, -24.0));
    a.fixture.advance(1.0).click_at(past).settle();
    assert_eq!(*a.value.borrow(), before);
    assert_eq!(a.ended.get(), 0);
}

/// A click 18 px below and 5 px along from the start adds nothing (measured in the reference application); one 18 px
/// below and 20 px along still does.
#[trial]
fn a_click_beside_the_start_adds_nothing() {
    let mut a = adds();
    let before = a.value.borrow().clone();
    let beside = a.screen(0.0, vec2(5.0, 18.0));
    a.fixture.click_at(beside).settle();
    assert_eq!(*a.value.borrow(), before, "nothing beside the start");
    assert_eq!(a.ended.get(), 0);
    let further = a.screen(0.0, vec2(20.0, 18.0));
    a.fixture.advance(1.0).click_at(further).settle();
    assert_eq!(a.value.borrow().stops.color.len(), 4, "further along the band adds a stop");
}

/// A click on the line's extension 19 px before the start adds a stop at the start.
#[trial]
fn a_click_on_the_extension_before_the_start_adds_a_stop_at_the_start() {
    let mut a = adds();
    let before_start = a.screen(0.0, vec2(-19.0, 0.0));
    a.fixture.click_at(before_start).settle();
    let value = a.value.borrow().clone();
    assert_eq!(value.stops.color.len(), 4);
    assert_eq!(value.stops.color.iter().filter(|s| s.location == 0.0).count(), 2, "the new stop sits at 0 %");
    assert!(value.stops.color.iter().any(|s| s.location == 0.0 && s.color == red()));
}

/// A drag that starts in the band is the canvas tool's, as one that starts away from the line: the gradient stays.
#[trial]
fn a_drag_from_the_band_is_the_canvas_tools() {
    let mut a = adds();
    let before = a.value.borrow().clone();
    let from = a.screen(0.35, vec2(0.0, -15.0));
    a.fixture.drag_at(from, vec2(40.0, 30.0)).settle();
    assert_eq!(*a.value.borrow(), before, "the drag adds and moves nothing");
    assert!(a.canvas_dragged.get(), "the canvas under the overlay takes the drag");
}

/// The band shows an arrow with a plus, painted so every system shows the plus; the line keeps its move cursor.
#[trial]
fn the_band_shows_its_own_cursor() {
    let mut a = adds();
    let beside = a.screen(0.35, vec2(0.0, -15.0));
    a.fixture.frame(vec![pointer::moved(beside)]).frame(Vec::new());
    let arrow_plus = craft_behavior::PaintedCursor::badged(craft_behavior::CursorIcon::Default, craft_behavior::CursorBadge::Add);
    assert_eq!(craft_ui::runtime::cursor::current(a.fixture.ctx()), Some(arrow_plus.into()));
    let on_line = a.screen(0.375, Vec2::ZERO);
    a.fixture.frame(vec![pointer::moved(on_line)]).frame(Vec::new());
    assert_eq!(a.fixture.cursor_icon(), egui::CursorIcon::Move);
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
fn angle_start_keyboard_focus_marks_the_center_disc() {
    for locations in [&[0.0, 0.5, 1.0][..], &[0.2, 0.8][..]] {
        let mut s = angle_shown(circle_style(), locations);
        let start = s.fixture.by_label("Start point").unwrap();
        let stop = s.fixture.by_label(&format!("Color stop 1 of {}", locations.len())).unwrap();
        assert!(start.center().distance(stop.center()) > 100.0, "the first stop sits on the circle, away from the centre");
        let neutral = small_marker_shapes(&mut s.fixture, start.center());
        assert!(!neutral.is_empty(), "the centre disc is painted");
        s.fixture.key(Key::Tab, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).key(Key::PageDown, Modifiers::NONE).settle();
        assert_eq!(s.fixture.tree().focused_key(), start.node);
        // As on the other styles, the start selects the stop it stands for.
        assert_eq!(*s.selected.borrow(), Some(StopRef::Color(0)));
        let focused = small_marker_shapes(&mut s.fixture, start.center());
        assert!(focused.iter().any(|shape| shape.0 > neutral.iter().map(|s| s.0).fold(0.0, f32::max)), "focus enlarges the center marker");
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

/// A slow drag smaller than slop moves the whole line by the drag, wherever on the line it begins; a click does nothing,
/// a slow one included. A slow click on a stop picks it and moves nothing, and a slow Shift+click on the line asks for no
/// new line where Shift draws one.
#[trial]
fn a_slow_press_drags_the_line_and_picks_a_stop() {
    let by = egui::vec2(2.0, 2.0);
    let on_line = |s: &Shown| {
        let end = |name: &str| s.fixture.by_label(name).expect("the line's end").center();
        end("Start point").lerp(end("End point"), 0.35)
    };
    let mut s = shown();
    let before = s.value.borrow().clone();
    let at = on_line(&s);
    s.fixture.drag_at(at, by).settle();
    assert_eq!(*s.value.borrow(), before, "a click moves nothing");
    s.fixture.advance(1.0).drag_slowly_at(at, by).settle();
    assert_ne!(s.value.borrow().line, before.line, "a slow small drag moves the line");
    assert_eq!(s.value.borrow().stops, before.stops);
    let moved = s.value.borrow().line.start - before.line.start;

    let mut s = shown();
    let end = |name: &str| s.fixture.by_label(name).expect("the line's end").center();
    let elsewhere = end("Start point").lerp(end("End point"), 0.65);
    s.fixture.drag_slowly_at(elsewhere, egui::Vec2::ZERO).settle();
    assert_eq!(s.ended.borrow().0, 0, "a slow click edits nothing");
    s.fixture.advance(1.0).drag_slowly_at(elsewhere, by).settle();
    let again = s.value.borrow().line.start - before.line.start;
    assert!((again - moved).hypot() < 0.01, "the line moves by the drag alone: {again:?} and {moved:?}");

    let mut s = shown();
    let stop = s.fixture.by_label("Color stop 2 of 3").expect("the middle stop").center();
    s.fixture.drag_slowly_at(stop, by).settle();
    assert_eq!(*s.selected.borrow(), Some(StopRef::Color(1)), "a slow click picks the stop");
    assert_eq!(*s.value.borrow(), before, "and moves nothing");

    let mut s = shown_options(false, true);
    let at = on_line(&s);
    s.fixture.hold(Modifiers::SHIFT).drag_slowly_at(at, by).settle();
    assert!(s.drawn.borrow().is_empty(), "a slow Shift+click draws no line");
    assert_eq!(*s.value.borrow(), before);
}
