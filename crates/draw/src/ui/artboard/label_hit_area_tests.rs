//! The hit area of an artboard's name label (photocraft#25452): the band above the board's top edge, from just right of
//! its left edge over about a third of its width, at least about 100 screen points and never past its right edge.
//!
//! The distances are the issue's, measured from the board's top-left corner on screen. The canvas and the overlay run as
//! an app runs them; every probe is a press on a fresh canvas.

use super::{ArtboardEvent, ArtboardItem, ArtboardOverlay};
use craft_behavior::kurbo::{Point, Rect, Size};
use craft_behavior::{CanvasView, CursorIcon, EditEvent};
use craft_ui::canvas::{Canvas, NavigationOptions};
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Modifiers, Pos2, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

const SIZE: Size = Size::new(2000.0, 1000.0);
const CORNER: Point = Point::new(300.0, 200.0);

/// What a test makes of the plain view.
type Turn = fn(CanvasView) -> CanvasView;

struct Rig {
    fixture: Fixture,
    view: Rc<RefCell<Option<CanvasView>>>,
    events: Rc<RefCell<Vec<ArtboardEvent>>>,
}

impl Rig {
    /// A board `width` wide at [`CORNER`], its corner 60, 100 from the canvas's at `zoom`, in the view `turn` makes of it.
    fn new(name: &str, width: f64, zoom: f64, turn: Turn) -> Self {
        Self::shown(name, width, zoom, turn, false)
    }

    /// [`Self::new`], with the labels alone under `labels_only`, as an app's move tool shows the overlay.
    fn shown(name: &str, width: f64, zoom: f64, turn: Turn, labels_only: bool) -> Self {
        let items = vec![ArtboardItem::new(name, Rect::from_origin_size(CORNER, (width, 400.0)))];
        let (seen, events) = (Rc::new(RefCell::new(None)), Rc::new(RefCell::new(Vec::new())));
        let (view_out, log) = (Rc::clone(&seen), Rc::clone(&events));
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let centre =
                Point::new(CORNER.x + (f64::from(room.width()) / 2.0 - 60.0) / zoom, CORNER.y + (f64::from(room.height()) / 2.0 - 100.0) / zoom);
            let view = turn(CanvasView::new(room, centre, zoom));
            *view_out.borrow_mut() = Some(view);
            let mut navigation = NavigationOptions::default();
            navigation.overscroll = true;
            Canvas::new("Document").document(SIZE).navigation(navigation).view(view).show(ui, |ui, body| {
                let overlay = ArtboardOverlay::new("Artboards", &items, &[]);
                let overlay = if labels_only { overlay.labels_only(CursorIcon::Move.into()) } else { overlay };
                let overlay = overlay.show_at(ui, body.rect);
                log.borrow_mut().extend(overlay.events);
            });
        });
        fixture.window(Vec2::new(900.0, 600.0));
        fixture.settle();
        fixture.hold(Modifiers::NONE);
        Rig { fixture, view: seen, events }
    }

    /// The screen point `dx` right of the board's top-left corner and `dy` below it.
    fn at(&self, dx: f32, dy: f32) -> Pos2 {
        self.view.borrow().expect("the canvas ran").to_screen(CORNER) + Vec2::new(dx, dy)
    }

    fn press(&mut self, at: Pos2) {
        self.fixture.frame(vec![pointer::moved(at)]);
        self.fixture.frame(vec![pointer::press(at)]);
    }

    fn release(&mut self, at: Pos2) {
        self.fixture.frame(vec![pointer::release(at)]);
        self.fixture.frame(Vec::new());
    }

    /// Whether the overlay has reported an event that `is` one of those looked for.
    fn reported(&self, is: impl Fn(&ArtboardEvent) -> bool) -> bool {
        self.events.borrow().iter().any(is)
    }
}

/// Whether a press `dx` right of and `dy` below the top-left corner of a board `width` wide at `zoom` picks the board.
fn picks(width: f64, zoom: f64, dx: f32, dy: f32) -> bool {
    let mut rig = Rig::new("Board1", width, zoom, |view| view);
    let at = rig.at(dx, dy);
    rig.press(at);
    rig.release(at);
    rig.reported(|event| matches!(event, ArtboardEvent::Select { indices, .. } if indices == &[0]))
}

/// Along the board: a third of its width at 100 % and at other zooms, about 100 points on a narrow board, and the whole
/// board but nothing past it when it is narrower than that.
#[trial]
fn the_label_reaches_a_third_of_the_board_and_never_past_it() {
    for (width, zoom, hit, miss) in [
        (400.0, 1.0, 130.0, 140.0),
        (1200.0, 1.0, 395.0, 410.0),
        (150.0, 1.0, 99.0, 105.0),
        (1200.0, 2.0 / 3.0, 255.0, 278.0),
        (150.0, 2.0 / 3.0, 97.0, 103.0),
    ] {
        assert!(picks(width, zoom, hit, -2.0), "{width} px at {zoom}: {hit} from the left edge is on the label");
        assert!(!picks(width, zoom, miss, -2.0), "{width} px at {zoom}: {miss} from the left edge is past the label");
    }
}

/// Up from the board: from about 21 points above the top edge down to the row just above it. The board's own top row
/// is not the label's, and neither is anything left of the board.
#[trial]
fn the_label_fills_the_band_above_the_board_and_not_the_board() {
    for dy in [-20.0, -10.0, -1.0] {
        assert!(picks(400.0, 1.0, 60.0, dy), "{dy} from the top edge is on the label");
    }
    for dy in [-24.0, 0.0, 2.0] {
        assert!(!picks(400.0, 1.0, 60.0, dy), "{dy} from the top edge is not on the label");
    }
    assert!(!picks(400.0, 1.0, -2.0, -10.0), "left of the board is not on the label");
}

/// Whether a drag from `then` right after a click at `first`, both from the board's corner, moves the board.
fn moves_after_a_click(first: (f32, f32), then: (f32, f32)) -> bool {
    let mut rig = Rig::new("Board1", 400.0, 1.0, |view| view);
    let at = rig.at(first.0, first.1);
    rig.press(at);
    rig.release(at);
    let from = rig.at(then.0, then.1);
    rig.press(from);
    let to = from + Vec2::new(40.0, 30.0);
    rig.fixture.frame(vec![pointer::moved(to)]);
    rig.release(to);
    rig.reported(|event| matches!(event, ArtboardEvent::Move { event: EditEvent::Commit { .. }, .. }))
}

/// Only the name itself can be renamed by a double click, so a drag right after a click still moves the board when it
/// starts beside, above or below the name.
#[trial]
fn a_drag_right_after_a_click_moves_the_board_except_from_the_name() {
    assert!(moves_after_a_click((120.0, -5.0), (120.0, -5.0)), "a click and a drag beside the name");
    for from in [(120.0, -10.0), (10.0, -20.5), (10.0, -1.0)] {
        assert!(moves_after_a_click((10.0, -10.0), from), "a click on the name, then a drag from {from:?} off it");
    }
    assert!(!moves_after_a_click((10.0, -10.0), (10.0, -10.0)), "the second press on the name is not the overlay's");
}

/// In a turned or mirrored view the band above the corner can lie on the board, so only the name takes the press there,
/// however small the turn is.
#[trial]
fn in_a_turned_or_mirrored_view_only_the_name_is_the_label() {
    let turns: [(&str, Turn); 3] = [
        ("turned", |mut view| {
            view.rotation = -45.0;
            view
        }),
        ("barely turned", |mut view| {
            view.rotation = -0.05;
            view
        }),
        ("mirrored", |mut view| {
            view.flip_x = true;
            view
        }),
    ];
    for (name, turn) in turns {
        let picks = |dx: f32| {
            let mut rig = Rig::new("Board1", 400.0, 1.0, turn);
            let at = rig.at(dx, -10.0);
            rig.press(at);
            rig.reported(|_| true)
        };
        assert!(picks(8.0), "{name}: the name");
        assert!(!picks(80.0), "{name}: beside the name");
    }
}

/// With the labels alone, as an app's move tool shows the overlay, a label reaches as far as with the Artboard tool: the
/// press that switches the tool goes on as a drag there.
#[trial]
fn with_labels_only_the_label_has_the_same_reach() {
    let picks = |dx: f32, dy: f32| {
        let mut rig = Rig::shown("Board1", 400.0, 1.0, |view| view, true);
        let at = rig.at(dx, dy);
        rig.press(at);
        rig.reported(|event| matches!(event, ArtboardEvent::Select { indices, .. } if indices == &[0]))
    };
    for (dx, dy) in [(130.0, -2.0), (60.0, -20.0)] {
        assert!(picks(dx, dy), "{dx}, {dy} from the corner is on the label");
    }
    for (dx, dy) in [(140.0, -2.0), (60.0, -24.0), (60.0, 2.0)] {
        assert!(!picks(dx, dy), "{dx}, {dy} from the corner is not on the label");
    }
}
