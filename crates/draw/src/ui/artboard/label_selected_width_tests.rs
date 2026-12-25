//! The `Pasteboard` draws the selected board's name semibold (photocraft#25454), so the name's label reaches as far as
//! that wider text, with the Artboard tool and with the labels alone.

use super::{ArtboardEvent, ArtboardItem, ArtboardOverlay};
use craft_behavior::kurbo::{Point, Rect, Size};
use craft_behavior::{CanvasView, CursorIcon};
use craft_ui::canvas::{Canvas, NavigationOptions, PageFrame, Pasteboard};
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::fonts::{deflated_default_definitions, load};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Modifiers, Pos2, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// Longer than a third of the board, so the label ends with the name.
const NAME: &str = "Mobile homepage with a long name";
const BOARD: Rect = Rect::new(100.0, 100.0, 400.0, 400.0);

/// The board with its name drawn over it, selected or not, and what the overlay reports.
fn rig(selected: bool, labels_only: bool) -> (Fixture, Rc<RefCell<Vec<ArtboardEvent>>>) {
    let items = vec![ArtboardItem::new(NAME, BOARD)];
    let pages = [PageFrame::new(BOARD).name(NAME).active(selected)];
    let events = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(250.0, 250.0), 1.0);
        let mut navigation = NavigationOptions::default();
        navigation.overscroll = true;
        Canvas::new("Document").document(Size::new(500.0, 500.0)).navigation(navigation).view(view).show(ui, |ui, body| {
            Pasteboard::new("Pasteboard", &pages).show_at(ui, body.rect);
            let boards: &[usize] = if selected { &[0] } else { &[] };
            let overlay = ArtboardOverlay::new("Artboards", &items, boards);
            let overlay = if labels_only { overlay.labels_only(CursorIcon::Move.into()) } else { overlay };
            log.borrow_mut().extend(overlay.show_at(ui, body.rect).events);
        });
    });
    // Loaded as an app loads them, so the semibold family is used.
    load(fixture.ctx(), deflated_default_definitions());
    fixture.window(Vec2::new(900.0, 600.0));
    fixture.settle();
    fixture.hold(Modifiers::NONE);
    (fixture, events)
}

fn name_end(fixture: &Fixture) -> Pos2 {
    let name = fixture.texts().iter().find(|text| text.text == NAME).expect("the board's name is drawn").rect;
    Pos2::new(name.right(), name.center().y)
}

#[trial]
fn a_drag_from_the_end_of_the_selected_boards_name_is_the_labels() {
    for labels_only in [false, true] {
        let regular = name_end(&rig(false, labels_only).0);
        let (mut fixture, events) = rig(true, labels_only);
        let end = name_end(&fixture);
        assert!(end.x > regular.x + 2.0, "the selected board's name ends at {end:?}, past the regular one at {regular:?}");
        let from = end - Vec2::new(1.0, 0.0);
        fixture.frame(vec![pointer::moved(from)]);
        fixture.frame(vec![pointer::press(from)]);
        fixture.frame(vec![pointer::moved(from + Vec2::new(40.0, 30.0))]);
        fixture.frame(vec![pointer::release(from + Vec2::new(40.0, 30.0))]);
        fixture.frame(Vec::new());
        assert!(!events.borrow().is_empty(), "labels only: {labels_only}: the label takes the drag at {from:?}");
    }
}

const SECOND: &str = "Second page with a long name";
const BOARD_TWO: Rect = Rect::new(100.0, 500.0, 400.0, 800.0);

/// Two boards with their names drawn over them, those of `selected` marked active as a story marks every selected
/// board, and what the overlay reports.
fn rig_two(selected: &[usize], labels_only: bool) -> (Fixture, Rc<RefCell<Vec<ArtboardEvent>>>) {
    let items = vec![ArtboardItem::new(NAME, BOARD), ArtboardItem::new(SECOND, BOARD_TWO)];
    let pages =
        [PageFrame::new(BOARD).name(NAME).active(selected.contains(&0)), PageFrame::new(BOARD_TWO).name(SECOND).active(selected.contains(&1))];
    let selected = selected.to_vec();
    let events = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(250.0, 450.0), 1.0);
        let mut navigation = NavigationOptions::default();
        navigation.overscroll = true;
        Canvas::new("Document").document(Size::new(500.0, 900.0)).navigation(navigation).view(view).show(ui, |ui, body| {
            Pasteboard::new("Pasteboard", &pages).show_at(ui, body.rect);
            let overlay = ArtboardOverlay::new("Artboards", &items, &selected);
            let overlay = if labels_only { overlay.labels_only(CursorIcon::Move.into()) } else { overlay };
            log.borrow_mut().extend(overlay.show_at(ui, body.rect).events);
        });
    });
    // Loaded as an app loads them, so the semibold family is used.
    load(fixture.ctx(), deflated_default_definitions());
    fixture.window(Vec2::new(900.0, 600.0));
    fixture.settle();
    fixture.hold(Modifiers::NONE);
    (fixture, events)
}

fn second_name_end(fixture: &Fixture) -> Pos2 {
    let name = fixture.texts().iter().find(|text| text.text == SECOND).expect("the second board's name is drawn").rect;
    Pos2::new(name.right(), name.center().y)
}

#[trial]
fn a_drag_from_the_end_of_a_second_selected_boards_name_is_the_labels() {
    for labels_only in [false, true] {
        let regular = second_name_end(&rig_two(&[0], labels_only).0);
        let (mut fixture, events) = rig_two(&[0, 1], labels_only);
        let end = second_name_end(&fixture);
        assert!(end.x > regular.x + 2.0, "the second selected board's name ends at {end:?}, past the regular one at {regular:?}");
        let from = end - Vec2::new(1.0, 0.0);
        fixture.frame(vec![pointer::moved(from)]);
        fixture.frame(vec![pointer::press(from)]);
        fixture.frame(vec![pointer::moved(from + Vec2::new(40.0, 30.0))]);
        fixture.frame(vec![pointer::release(from + Vec2::new(40.0, 30.0))]);
        fixture.frame(Vec::new());
        assert!(!events.borrow().is_empty(), "labels only: {labels_only}: the label takes the drag at {from:?}");
    }
}

/// Photoshop's rules: several selected boards have no handles, so a drag from the active board's right edge resizes
/// nothing, and a drag of one board's name moves them all (photocraft#33193).
#[trial]
fn several_selected_boards_move_together_and_have_no_handles() {
    let drag = |selected: &[usize], from: fn(&Fixture) -> Pos2| {
        let (mut fixture, events) = rig_two(selected, false);
        let from = from(&fixture);
        fixture.frame(vec![pointer::moved(from)]);
        fixture.frame(vec![pointer::press(from)]);
        fixture.frame(vec![pointer::moved(from + Vec2::new(40.0, 30.0))]);
        fixture.frame(vec![pointer::release(from + Vec2::new(40.0, 30.0))]);
        fixture.frame(Vec::new());
        events.take()
    };
    // The active board's right-edge handle: the name starts at the board's left edge, the board is 300 wide.
    let handle = |fixture: &Fixture| {
        let name = fixture.texts().iter().find(|text| text.text == NAME).expect("the board's name is drawn").rect;
        Pos2::new(name.left() + 300.0, name.bottom() + 150.0)
    };
    let resizes = |events: &[ArtboardEvent]| events.iter().any(|event| matches!(event, ArtboardEvent::Resize { .. }));
    assert!(resizes(&drag(&[0], handle)), "one selected board resizes by its handle");
    assert!(!resizes(&drag(&[0, 1], handle)), "two selected boards have no handles");
    let moved = drag(&[0, 1], |fixture| second_name_end(fixture) - Vec2::new(20.0, 0.0));
    let moves = |event: &ArtboardEvent| matches!(event, ArtboardEvent::Move { indices, .. } if indices[..] == [0, 1]);
    assert!(!moved.is_empty() && moved.iter().all(moves), "the drag moves both boards and selects nothing else: {moved:?}");
}
