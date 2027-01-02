//! The `Pasteboard` draws the selected board's name semibold (photocraft#25454), so the name's label reaches as far as
//! that wider text, with the Artboard tool and with the labels alone.

use super::{ArtboardEvent, ArtboardItem, ArtboardOverlay};
use craft_behavior::kurbo::{Point, Rect, Size};
use craft_behavior::{CanvasView, CursorIcon, EditEvent};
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

/// Photoshop's rules: several selected boards have no handles; a drag from the edge of one, where the active board alone
/// is resized by its handle, moves them all, and so does a drag of one's name (photocraft#33193).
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
    // The middle of the first board's right edge: its bottom-right corner is 100 above and 300 right of the second
    // board's top-left one, where that board's name shows. The first board's own name is out of view.
    let edge = |fixture: &Fixture| {
        let name = fixture.texts().iter().find(|text| text.text == SECOND).expect("the second board's name is drawn").rect;
        Pos2::new(name.left() + 300.0, name.bottom() - 250.0)
    };
    let resized = drag(&[0], edge);
    assert!(resized.iter().any(|event| matches!(event, ArtboardEvent::Resize { .. })), "one selected board has a handle: {resized:?}");
    let moves = |event: &ArtboardEvent| matches!(event, ArtboardEvent::Move { indices, .. } if indices[..] == [0, 1]);
    for moved in [drag(&[0, 1], edge), drag(&[0, 1], |fixture| second_name_end(fixture) - Vec2::new(20.0, 0.0))] {
        assert!(!moved.is_empty() && moved.iter().all(moves), "the drag moves both boards and selects nothing else: {moved:?}");
    }
}

/// The change a host makes to its boards and its selection while a drag runs.
type Change = fn(&mut Vec<ArtboardItem>, &mut Vec<usize>);

/// The second board's rect where a drag to the right by `by` has it.
fn dragged(by: f64) -> Rect {
    BOARD_TWO + craft_behavior::kurbo::Vec2::new(by, 0.0)
}

/// What the overlay reports of a drag over `items` with the first board selected, pressed at `from` measured from the
/// start of the second board's name, when `changes` hit the boards or the selection between the drag and the release, one a
/// frame.
fn drag_through(items: Vec<ArtboardItem>, from: Vec2, changes: &[Change]) -> Vec<ArtboardEvent> {
    let document = Rc::new(RefCell::new((items, vec![0usize])));
    let shown = Rc::clone(&document);
    let events = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(250.0, 450.0), 1.0);
        let mut navigation = NavigationOptions::default();
        navigation.overscroll = true;
        let (items, boards) = shown.borrow().clone();
        let pages: Vec<_> = items.iter().map(|item| PageFrame::new(item.rect).name(item.name.clone())).collect();
        Canvas::new("Document").document(Size::new(500.0, 900.0)).navigation(navigation).view(view).show(ui, |ui, body| {
            Pasteboard::new("Pasteboard", &pages).show_at(ui, body.rect);
            log.borrow_mut().extend(ArtboardOverlay::new("Artboards", &items, &boards).show_at(ui, body.rect).events);
        });
    });
    load(fixture.ctx(), deflated_default_definitions());
    fixture.window(Vec2::new(900.0, 600.0));
    fixture.settle();
    fixture.hold(Modifiers::NONE);
    let name = fixture.texts().iter().find(|text| text.text == SECOND).expect("the second board's name is drawn").rect;
    let from = name.left_bottom() + from;
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(from + Vec2::new(40.0, 0.0))]);
    for change in changes {
        {
            let (items, boards) = &mut *document.borrow_mut();
            change(items, boards);
        }
        fixture.frame(vec![pointer::moved(from + Vec2::new(60.0, 0.0))]);
    }
    fixture.frame(vec![pointer::release(from + Vec2::new(60.0, 0.0))]);
    fixture.frame(Vec::new());
    events.take()
}

/// What the overlay reports of a resize of the first of two boards through `change` ([`drag_through`]).
fn resize_through(change: Change) -> Vec<ArtboardEvent> {
    // The middle of the first board's right edge.
    let events = drag_through(vec![ArtboardItem::new(NAME, BOARD), ArtboardItem::new(SECOND, BOARD_TWO)], Vec2::new(300.0, -250.0), &[change]);
    let resizes: Vec<_> = events.iter().filter(|event| matches!(event, ArtboardEvent::Resize { .. })).cloned().collect();
    assert!(!resizes.is_empty(), "the resize began: {events:?}");
    resizes
}

/// What the overlay reports of a move of the second of three boards by its name through `changes` ([`drag_through`]).
fn move_through(changes: &[Change]) -> Vec<ArtboardEvent> {
    let third = ArtboardItem::new("Third page", Rect::new(500.0, 500.0, 800.0, 800.0));
    let boards = vec![ArtboardItem::new(NAME, BOARD), ArtboardItem::new(SECOND, BOARD_TWO), third];
    let events = drag_through(boards, Vec2::new(10.0, -5.0), changes);
    let moves: Vec<_> = events.iter().filter(|event| matches!(event, ArtboardEvent::Move { .. })).cloned().collect();
    let second = |event: &ArtboardEvent| matches!(event, ArtboardEvent::Move { indices, .. } if indices[..] == [1]);
    assert!(!moves.is_empty() && moves.iter().all(second), "the move of the second board began: {events:?}");
    moves
}

fn commits(event: &ArtboardEvent) -> bool {
    matches!(event, ArtboardEvent::Resize { event: EditEvent::Commit { .. }, .. })
}

/// A resize that began under one selected board still ends with its commit when the selection grows to two boards, which
/// have no handles, before the release.
#[trial]
fn a_resize_in_progress_ends_when_the_selection_grows() {
    let resizes = resize_through(|_, selected| selected.push(1));
    assert!(resizes.last().is_some_and(commits), "the release commits the resize: {resizes:?}");
}

/// A resize whose board is deleted or locked before the release ends in a cancel, never in a commit at its index.
#[trial]
fn a_resize_of_a_board_deleted_or_locked_meanwhile_is_cancelled() {
    let deleted = resize_through(|items, selected| {
        items.remove(0);
        selected.clear();
    });
    let locked = resize_through(|items, _| items[0].locked = true);
    for resizes in [deleted, locked] {
        assert!(!resizes.iter().any(commits), "nothing commits: {resizes:?}");
        assert!(matches!(resizes.last(), Some(ArtboardEvent::Resize { event: EditEvent::Cancel { .. }, .. })), "it is cancelled: {resizes:?}");
    }
}

/// A move whose board can no longer take it before the release ends in one cancel, never in a commit: another board
/// would move in its place, or a locked one.
#[trial]
fn a_move_of_a_board_deleted_reordered_or_locked_meanwhile_is_cancelled() {
    let changes: [(&str, &[Change]); 6] = [
        ("a board before it deleted", &[|items, _| drop(items.remove(0))]),
        ("the board itself deleted", &[|items, _| drop(items.remove(1))]),
        ("reordered", &[|items, _| items.swap(1, 2)]),
        (
            "reordered, the other board where the drag has the moved one",
            &[|items, _| {
                items[2].rect = dragged(40.0);
                items.swap(1, 2);
            }],
        ),
        (
            "the other board renamed, then reordered in the same way",
            &[
                |items, _| items[2].name = "Renamed page".to_owned(),
                |items, _| {
                    items[2].rect = dragged(60.0);
                    items.swap(1, 2);
                },
            ],
        ),
        ("locked", &[|items, _| items[1].locked = true]),
    ];
    for (case, change) in changes {
        let moves = move_through(change);
        let ends = |event: &&ArtboardEvent| matches!(event, ArtboardEvent::Move { event: EditEvent::Commit { .. } | EditEvent::Cancel { .. }, .. });
        assert_eq!(moves.iter().filter(ends).count(), 1, "{case}: the move ends once: {moves:?}");
        assert!(matches!(moves.last(), Some(ArtboardEvent::Move { event: EditEvent::Cancel { .. }, .. })), "{case}: it is cancelled: {moves:?}");
    }
}

/// A change that leaves the moved board itself in its place does not end its move: a rename, a host that shows the board
/// where the drag has it, another selection, another board locked.
#[trial]
fn a_move_goes_on_while_its_board_stays_the_same() {
    let changes: [(&str, &[Change]); 6] = [
        ("renamed", &[|items, _| items[1].name = "Renamed page".to_owned()]),
        ("given the name another board has", &[|items, _| items[1].name = items[2].name.clone()]),
        ("shown where the drag has it", &[|items, _| items[1].rect = dragged(40.0)]),
        ("renamed and shown where the drag has it", &[|items, _| items[1] = ArtboardItem::new("Renamed page", dragged(40.0))]),
        ("another selection", &[|_, selected| *selected = vec![2]]),
        ("another board locked", &[|items, _| items[0].locked = true]),
    ];
    for (case, change) in changes {
        let moves = move_through(change);
        let commit = |event: &ArtboardEvent| match event {
            ArtboardEvent::Move { event: EditEvent::Commit { after, .. }, .. } => Some(after.x),
            _ => None,
        };
        assert_eq!(moves.last().and_then(commit), Some(60.0), "{case}: the release commits the move: {moves:?}");
    }
}
