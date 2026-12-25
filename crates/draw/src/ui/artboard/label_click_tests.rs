//! A click on the name label of a board that is already selected (photocraft#25453): an app shows a board as selected
//! for a layer inside it, so the click reports the board again. A drag there reports only the move.

use super::{ArtboardEvent, ArtboardItem, ArtboardOverlay};
use craft_behavior::kurbo::{Point, Rect, Size};
use craft_behavior::{CanvasView, EditEvent};
use craft_ui::canvas::{Canvas, NavigationOptions};
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Modifiers, Pos2, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

const SIZE: Size = Size::new(1000.0, 700.0);
const BOARD_1: Rect = Rect::new(50.0, 50.0, 450.0, 450.0);
const BOARD_2: Rect = Rect::new(550.0, 50.0, 950.0, 450.0);
const CONTENT: Rect = Rect::new(100.0, 100.0, 200.0, 200.0);

/// Presses at `at` (from the first board's top-left corner on screen) with that board selected, and `locked` or not,
/// moves by `by` and releases: what the overlay reported.
fn gesture(locked: bool, at: Vec2, by: Vec2) -> Vec<ArtboardEvent> {
    let moves = if by == Vec2::ZERO { None } else { Some(pointer::moved as fn(Pos2) -> egui::Event) };
    press(locked, at, by, moves).1
}

/// As [`gesture`], with the event `between` the press and the release: what the overlay reported by the press frame,
/// then in all.
fn press(locked: bool, at: Vec2, by: Vec2, between: Option<fn(Pos2) -> egui::Event>) -> (Vec<ArtboardEvent>, Vec<ArtboardEvent>) {
    let mut first = ArtboardItem::new("Board1", BOARD_1);
    first.content = vec![CONTENT];
    first.locked = locked;
    let items = vec![first, ArtboardItem::new("Board2", BOARD_2)];
    let (view, events) = (Rc::new(RefCell::new(None)), Rc::new(RefCell::new(Vec::new())));
    let (seen, log) = (Rc::clone(&view), Rc::clone(&events));
    let mut fixture = Fixture::new(move |ui| {
        let shown = CanvasView::new(ui.available_rect_before_wrap(), Point::new(500.0, 350.0), 0.5);
        *seen.borrow_mut() = Some(shown);
        let mut navigation = NavigationOptions::default();
        navigation.overscroll = true;
        Canvas::new("Document").document(SIZE).navigation(navigation).view(shown).show(ui, |ui, body| {
            log.borrow_mut().extend(ArtboardOverlay::new("Artboards", &items, &[0]).show_at(ui, body.rect).events);
        });
    });
    fixture.window(Vec2::new(900.0, 600.0));
    fixture.settle();
    fixture.hold(Modifiers::NONE);
    let from: Pos2 = view.borrow().expect("the canvas ran").to_screen(BOARD_1.origin()) + at;
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![pointer::press(from)]);
    let at_press = events.borrow().clone();
    if let Some(between) = between {
        fixture.frame(vec![between(from + by)]);
    }
    fixture.frame(vec![pointer::release(from + by)]);
    fixture.frame(Vec::new());
    (at_press, events.take())
}

const LABEL: Vec2 = Vec2::new(8.0, -10.0);

#[trial]
fn a_click_on_a_selected_boards_label_reports_the_board() {
    for (locked, by) in [(false, Vec2::ZERO), (true, Vec2::ZERO), (true, Vec2::new(40.0, 30.0))] {
        let events = gesture(locked, LABEL, by);
        assert!(matches!(events.as_slice(), [ArtboardEvent::Select { indices, .. }] if indices == &[0]), "locked {locked}, by {by:?}: {events:?}");
    }
}

/// A locked board cannot move, so its label reports the board on the press and the release adds nothing.
#[trial]
fn a_press_on_a_selected_locked_boards_label_reports_the_board_at_once() {
    for by in [Vec2::ZERO, Vec2::new(40.0, 30.0)] {
        let moves = if by == Vec2::ZERO { None } else { Some(pointer::moved as fn(Pos2) -> egui::Event) };
        let (at_press, all) = press(true, LABEL, by, moves);
        assert!(matches!(at_press.as_slice(), [ArtboardEvent::Select { indices, .. }] if indices == &[0]), "by {by:?}: {at_press:?}");
        assert_eq!(all.len(), 1, "by {by:?}: {all:?}");
    }
}

#[trial]
fn a_drag_of_a_selected_boards_label_only_moves_it() {
    let events = gesture(false, LABEL, Vec2::new(40.0, 30.0));
    assert!(events.iter().any(|event| matches!(event, ArtboardEvent::Move { event: EditEvent::Commit { .. }, .. })), "{events:?}");
    assert!(events.iter().all(|event| matches!(event, ArtboardEvent::Move { .. })), "{events:?}");
}

/// The press machine reports that release as no click.
#[trial]
fn a_press_on_a_selected_boards_label_that_leaves_the_window_reports_nothing() {
    let (_, events) = press(false, LABEL, Vec2::ZERO, Some(|_| egui::Event::PointerGone));
    assert!(events.is_empty(), "{events:?}");
}

/// The content's press keeps the layer the app has selected.
#[trial]
fn a_click_on_a_selected_boards_content_reports_nothing() {
    let events = gesture(false, Vec2::new(50.0, 50.0), Vec2::ZERO);
    assert!(events.is_empty(), "{events:?}");
}
