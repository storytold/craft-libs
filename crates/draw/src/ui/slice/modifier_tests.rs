//! The keys of a new slice: Shift, Alt and Space while the Slice tool draws (storytold/photocraft#26598).

use super::{SliceEvent, SliceItem, SliceMode, SliceOrigin, SliceRules, SliceTool, SliceToolSettings};
use craft_behavior::geometry::Constraint;
use craft_behavior::kurbo::{Point, Rect};
use craft_behavior::{CanvasView, EditEvent};
use craft_ui::testing::{ToolFixture, trial};
use egui::{Event, Modifiers, PointerButton, Pos2};

/// The Slice tool on a canvas at 100 % whose document origin is the room's top left corner.
struct Board {
    fixture: ToolFixture<SliceTool>,
    /// Every event since the last [`Board::take`].
    log: Vec<SliceEvent>,
}

impl Board {
    fn new(style: Constraint) -> Self {
        let mut tool = SliceTool::new();
        tool.mode(SliceMode::Slice).settings(SliceToolSettings::new(style));
        let view = |room: egui::Rect| CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        let mut fixture = ToolFixture::with_view("Slices", tool, view, |_, _| {});
        // Room for the measured 600 x 400 document.
        fixture.fixture().room(egui::vec2(800.0, 600.0)).frame(Vec::new());
        let room = fixture.canvas().rect;
        assert!(room.width() >= 600.0 && room.height() >= 400.0, "the canvas holds the document: {room:?}");
        Board { fixture, log: Vec::new() }
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.fixture.fixture().frame(events);
        let events = self.fixture.tool_mut().take_events();
        self.log.extend(events);
    }

    fn at(&self, (x, y): (f64, f64)) -> Pos2 {
        self.fixture.canvas().rect.min + egui::vec2(x as f32, y as f32)
    }

    fn button(&mut self, p: (f64, f64), pressed: bool, modifiers: Modifiers) {
        let pos = self.at(p);
        self.frame(vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }]);
    }

    fn move_to(&mut self, p: (f64, f64), modifiers: Modifiers) {
        self.fixture.fixture().hold(modifiers);
        let pos = self.at(p);
        self.frame(vec![Event::PointerMoved(pos)]);
    }

    fn press(&mut self, p: (f64, f64), modifiers: Modifiers) {
        self.move_to(p, modifiers);
        self.button(p, true, modifiers);
    }

    fn release(&mut self, p: (f64, f64), modifiers: Modifiers) {
        self.button(p, false, modifiers);
        self.fixture.fixture().hold(Modifiers::NONE);
        self.frame(Vec::new());
    }

    /// Space goes down or up.
    fn space(&mut self, down: bool) {
        self.frame(vec![Event::Key { key: egui::Key::Space, physical_key: None, pressed: down, repeat: false, modifiers: Modifiers::NONE }]);
    }

    /// Press at `from`, move to `to` and release there, all with `modifiers`.
    fn drag(&mut self, from: (f64, f64), to: (f64, f64), modifiers: Modifiers) -> Drawn {
        self.press(from, modifiers);
        self.move_to(to, modifiers);
        self.release(to, modifiers);
        self.take()
    }

    /// Press at `from`, move to `mid`, then with Space held on to `held`, then with Space up to `to`, and release.
    fn drag_with_space(&mut self, from: (f64, f64), mid: (f64, f64), held: (f64, f64), to: (f64, f64)) -> Drawn {
        self.press(from, Modifiers::NONE);
        self.move_to(mid, Modifiers::NONE);
        self.space(true);
        self.move_to(held, Modifiers::NONE);
        self.space(false);
        self.move_to(to, Modifiers::NONE);
        self.release(to, Modifiers::NONE);
        self.take()
    }

    /// What the gesture since the last call proposed last and committed.
    fn take(&mut self) -> Drawn {
        let log = std::mem::take(&mut self.log);
        let proposed = log.iter().rev().find_map(|event| match event {
            SliceEvent::Draw(EditEvent::Update { value, .. }) => Some(*value),
            _ => None,
        });
        let committed = log.iter().find_map(|event| match event {
            SliceEvent::Draw(EditEvent::Commit { after, .. }) => Some(*after),
            _ => None,
        });
        Drawn { proposed, committed, log }
    }
}

/// A finished gesture.
#[derive(Debug)]
struct Drawn {
    /// The rectangle of the last `Update`, which the preview drew.
    proposed: Option<Rect>,
    committed: Option<Rect>,
    log: Vec<SliceEvent>,
}

const SHIFT_ALT: Modifiers = Modifiers { alt: true, ctrl: false, shift: true, mac_cmd: false, command: false };

/// The four gestures measured in the reference application on a 600 x 400 document, Style Normal, under the default
/// rules: Shift squares the slice on the shorter dragged side, Alt draws from the centre, both together a square from
/// the centre, and Space held moves the slice and resumes sizing when it goes up. The slice the drag proposed last is
/// the one the release makes.
#[trial]
fn shift_alt_and_space_shape_and_move_the_slice_being_drawn() {
    let mut board = Board::new(Constraint::Free);
    let cases = [
        ("Shift", Modifiers::SHIFT, (300.0, 50.0), (380.0, 90.0), Rect::new(300.0, 50.0, 340.0, 90.0)),
        ("Alt", Modifiers::ALT, (500.0, 300.0), (540.0, 330.0), Rect::new(460.0, 270.0, 540.0, 330.0)),
        ("Shift+Alt", SHIFT_ALT, (60.0, 340.0), (90.0, 360.0), Rect::new(40.0, 320.0, 80.0, 360.0)),
    ];
    for (name, modifiers, from, to, expected) in cases {
        let drawn = board.drag(from, to, modifiers);
        assert_eq!(drawn.committed, Some(expected), "{name}: {drawn:?}");
        assert_eq!(drawn.proposed, drawn.committed, "{name}: the preview is the slice made: {drawn:?}");
    }
    let drawn = board.drag_with_space((100.0, 100.0), (150.0, 140.0), (200.0, 180.0), (220.0, 200.0));
    assert_eq!(drawn.committed, Some(Rect::new(150.0, 140.0, 220.0, 200.0)), "Space: {drawn:?}");
    assert_eq!(drawn.proposed, drawn.committed, "Space: the preview is the slice made: {drawn:?}");
}

/// Space still held at the release: the slice lands where the preview showed it, moved and not resized.
#[trial]
fn a_release_with_space_held_makes_the_moved_slice() {
    let mut board = Board::new(Constraint::Free);
    board.press((100.0, 100.0), Modifiers::NONE);
    board.move_to((150.0, 140.0), Modifiers::NONE);
    board.space(true);
    board.move_to((200.0, 180.0), Modifiers::NONE);
    board.release((200.0, 180.0), Modifiers::NONE);
    board.space(false);
    let drawn = board.take();
    assert_eq!(drawn.committed, Some(Rect::new(150.0, 140.0, 200.0, 180.0)), "{drawn:?}");
    assert_eq!(drawn.proposed, drawn.committed, "{drawn:?}");
}

/// Fixed Ratio and Fixed Size draw the same slice with and without the keys.
#[trial]
fn the_fixed_styles_ignore_the_keys() {
    for style in [Constraint::Ratio(2.0, 1.0), Constraint::Size(30.0, 20.0)] {
        let mut board = Board::new(style);
        let (from, to) = ((100.0, 100.0), (220.0, 200.0));
        let plain = board.drag(from, to, Modifiers::NONE).committed;
        assert!(plain.is_some(), "{style:?} draws a slice");
        assert_eq!(board.drag(from, to, SHIFT_ALT).committed, plain, "{style:?} with Shift and Alt");
        assert_eq!(board.drag_with_space(from, (150.0, 140.0), (200.0, 180.0), to).committed, plain, "{style:?} with Space");
    }
}

/// A Shift-click under the default rules selects the slice under it alone: it adds nothing to the selection.
#[trial]
fn a_shift_click_selects_one_slice() {
    let mut board = Board::new(Constraint::Free);
    let items = [
        SliceItem::new(1, Some(1), Rect::new(0.0, 0.0, 100.0, 100.0), SliceOrigin::User),
        SliceItem::new(2, Some(2), Rect::new(200.0, 0.0, 300.0, 100.0), SliceOrigin::User),
    ];
    board.fixture.tool_mut().items(&items).selected(Some(1));
    board.press((250.0, 50.0), Modifiers::SHIFT);
    board.release((250.0, 50.0), Modifiers::SHIFT);
    let drawn = board.take();
    let selects: Vec<_> = drawn
        .log
        .iter()
        .filter_map(|event| match event {
            SliceEvent::Select { number, add, .. } => Some((*number, *add)),
            _ => None,
        })
        .collect();
    assert_eq!(selects, [(Some(2), false)], "{drawn:?}");
    assert!(drawn.committed.is_none(), "a click draws nothing: {drawn:?}");
}

/// The other preset keeps its drawing: Shift's square has the longer dragged side and Space moves nothing.
#[trial]
fn the_other_preset_keeps_the_longer_square_and_ignores_space() {
    let mut board = Board::new(Constraint::Free);
    board.fixture.tool_mut().rules(SliceRules::ILLUSTRATOR);
    let square = board.drag((300.0, 50.0), (380.0, 90.0), Modifiers::SHIFT).committed;
    assert_eq!(square, Some(Rect::new(300.0, 50.0, 380.0, 130.0)));
    let (from, to) = ((100.0, 100.0), (220.0, 200.0));
    let plain = board.drag(from, to, Modifiers::NONE).committed;
    assert_eq!(board.drag_with_space(from, (150.0, 140.0), (200.0, 180.0), to).committed, plain);
}

/// Between pixels (a view zoomed in, nothing to snap to) each edge rounds outwards on its own. A slice moved with Space
/// keeps the pixel size it had, whatever part of a pixel the pointer moves by, and a Shift+Alt slice stays a square.
#[trial]
fn between_pixels_a_moved_slice_keeps_its_size_and_a_centred_square_stays_square() {
    let mut board = Board::new(Constraint::Free);
    board.press((100.0, 100.0), Modifiers::NONE);
    board.move_to((150.0, 140.0), Modifiers::NONE);
    let before = board.take().proposed.expect("the drag proposes a slice");
    board.space(true);
    let mut at = (150.0, 140.0);
    for _ in 0..7 {
        at = (at.0 + 0.5, at.1 + 0.25);
        board.move_to(at, Modifiers::NONE);
        let moved = board.take().proposed.unwrap_or(before);
        assert_eq!((moved.width(), moved.height()), (before.width(), before.height()), "moved to {at:?}: {moved:?} from {before:?}");
    }
    board.release(at, Modifiers::NONE);
    board.space(false);
    let drawn = board.take();
    let made = drawn.committed.expect("the release makes the slice");
    assert_eq!((made.width(), made.height()), (before.width(), before.height()), "{drawn:?}");
    assert!(made.x0 > before.x0 && made.y0 > before.y0, "the slice moved with the pointer: {made:?} from {before:?}");

    for (from, to) in [((100.5, 100.0), (120.5, 120.0)), ((300.0, 100.5), (320.0, 110.5)), ((200.5, 300.0), (180.5, 280.0))] {
        let drawn = board.drag(from, to, SHIFT_ALT);
        let made = drawn.committed.expect("the drag makes a slice");
        assert_eq!(made.width(), made.height(), "from {from:?} to {to:?}: {drawn:?}");
        assert_eq!(drawn.proposed, drawn.committed, "the preview is the slice made: {drawn:?}");
    }
}

/// Between pixels, the slice Space moved is the slice made, whichever of Space and the mouse button goes up first, as
/// long as the pointer stands still: the part of a pixel the move left over neither moves nor resizes it.
#[trial]
fn between_pixels_a_still_pointer_makes_the_slice_the_preview_showed() {
    for (held, space_first) in [((150.5, 140.0), false), ((150.25, 140.25), true), ((151.75, 141.5), true), ((151.5, 139.5), false)] {
        let mut board = Board::new(Constraint::Free);
        board.press((100.0, 100.0), Modifiers::NONE);
        board.move_to((150.0, 140.0), Modifiers::NONE);
        let before = board.take().proposed.expect("the drag proposes a slice");
        board.space(true);
        board.move_to(held, Modifiers::NONE);
        let shown = board.take().proposed.unwrap_or(before);
        if space_first {
            board.space(false);
            board.release(held, Modifiers::NONE);
        } else {
            board.release(held, Modifiers::NONE);
            board.space(false);
        }
        let drawn = board.take();
        assert_eq!(drawn.committed, Some(shown), "Space held to {held:?}, up first: {space_first}: {drawn:?}");
        assert_eq!((shown.width(), shown.height()), (before.width(), before.height()), "held to {held:?}: {shown:?} from {before:?}");
    }
}
