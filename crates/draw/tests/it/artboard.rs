//! The Artboard tool's placing rule and the overlay's press areas, driven through the canvas fixtures' pointer input.

use craft_behavior::kurbo::{Point, Rect, Size};
use craft_behavior::{CancelReason, CanvasView, EditEvent};
use craft_draw::ui::{ArtboardEvent, ArtboardItem, ArtboardProperties, ArtboardTool};
use craft_ui::canvas::{CanvasTool, ToolAction, ToolContext, ToolKey, ToolPath, ToolPointer};
use craft_ui::primitives::Draw;
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::{Fixture, ToolFixture, pointer, trial};
use egui::Vec2;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Two fields of the Artboard section that report in one pass both change the board.
#[trial]
fn two_fields_of_the_properties_that_report_in_one_pass_both_apply() {
    let start = Rect::new(10.0, 20.0, 110.0, 70.0);
    for (labels, values, left) in
        [(["Width", "Height"], [200.0, 300.0], Rect::new(10.0, 20.0, 210.0, 320.0)), (["X", "Y"], [40.0, 60.0], Rect::new(40.0, 60.0, 140.0, 110.0))]
    {
        let held = Rc::new(Cell::new(start));
        let shown = Rc::clone(&held);
        let mut fixture = Fixture::new(move |ui| {
            let board = ArtboardItem::new("Board", shown.get());
            let out = ArtboardProperties::new(&board, &[]).show(ui);
            if let Some(rect) = out.rect.landed() {
                shown.set(*rect);
            }
        });
        fixture.settle();
        let fields = labels.map(|label| fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field")));
        let events = [0, 1].map(|at| access_request_on(AccessActionKind::SetValue(values[at]), &fields[at]));
        fixture.frame(events.to_vec()).settle();
        assert_eq!(held.get(), left, "{labels:?}");
    }
}

/// The tool for the fixture: it sets the shared placing size before every call and keeps the events the tool reported,
/// as the app would.
struct Driven {
    tool: ArtboardTool,
    placing: Rc<Cell<Option<Size>>>,
    log: Rc<RefCell<Vec<ArtboardEvent>>>,
}

impl Driven {
    fn with_tool<R>(&mut self, call: impl FnOnce(&mut ArtboardTool) -> R) -> R {
        self.tool.placing(self.placing.get());
        let result = call(&mut self.tool);
        self.log.borrow_mut().extend(self.tool.take_events());
        result
    }
}

impl CanvasTool for Driven {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        self.with_tool(|tool| tool.each_pass(cx));
    }

    fn cursor(&self, cx: &ToolContext<'_>) -> craft_behavior::Cursor {
        self.tool.cursor(cx)
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        self.with_tool(|tool| tool.press(pointer, cx))
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.with_tool(|tool| tool.drag(pointer, cx));
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.with_tool(|tool| tool.release(pointer, cx));
    }

    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        self.with_tool(|tool| tool.cancel(reason, cx));
    }

    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        self.with_tool(|tool| tool.key(key, cx))
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn takes_every_move(&self) -> bool {
        self.tool.takes_every_move()
    }

    fn autoscrolls(&self) -> bool {
        self.tool.autoscrolls()
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Artboard tool")
    }
}

/// The fixture, the size being placed and the events the tool raised.
type Shown = (ToolFixture<Driven>, Rc<Cell<Option<Size>>>, Rc<RefCell<Vec<ArtboardEvent>>>);

fn shown(placing: Option<Size>) -> Shown {
    let placing = Rc::new(Cell::new(placing));
    let log = Rc::new(RefCell::new(Vec::new()));
    let driven = Driven { tool: ArtboardTool::new(), placing: Rc::clone(&placing), log: Rc::clone(&log) };
    let fixture = ToolFixture::with_view(
        "Artboard",
        driven,
        |room| CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0),
        |_, _| {},
    );
    (fixture, placing, log)
}

/// While placing, a click on the pasteboard reports a board of the placing size at the click in whole pixels, and a drag
/// still draws; with no placing size a click hands over to the app's move tool (photocraft#33116). A drag that comes
/// back to its start is no click: it places nothing and hands nothing over.
#[trial]
fn placing_puts_a_board_at_a_click_and_a_drag_still_draws() {
    let size = Size::new(180.0, 240.0);
    let (mut fixture, placing, log) = shown(Some(size));
    let room = fixture.canvas();
    let at = room.center();
    fixture.press_at(at).release_at(at);
    let events: Vec<ArtboardEvent> = log.borrow_mut().drain(..).collect();
    match events.as_slice() {
        [ArtboardEvent::Place { rect, .. }] => {
            assert_eq!(Size::new(rect.width(), rect.height()), size);
            // The view puts document point (room/2, room/2) at the canvas centre, where the press lands.
            let centre = Point::new((f64::from(room.rect.width()) / 2.0).round(), (f64::from(room.rect.height()) / 2.0).round());
            assert_eq!(rect.origin(), centre);
        }
        other => panic!("a click while placing must report one Place, got {other:?}"),
    }

    fixture.drag(Vec2::new(60.0, 40.0));
    let events: Vec<ArtboardEvent> = log.borrow_mut().drain(..).collect();
    assert!(events.iter().all(|event| matches!(event, ArtboardEvent::Draw(_))), "a drag only draws: {events:?}");
    assert!(matches!(events.first(), Some(ArtboardEvent::Draw(EditEvent::Begin { .. }))), "{events:?}");
    assert!(matches!(events.last(), Some(ArtboardEvent::Draw(EditEvent::Commit { .. }))), "{events:?}");

    fixture.press_at(at).move_to(at + Vec2::new(60.0, 40.0)).move_to(at).release_at(at);
    let events: Vec<ArtboardEvent> = log.borrow_mut().drain(..).collect();
    assert!(matches!(events.last(), Some(ArtboardEvent::Draw(EditEvent::Cancel { .. }))), "a drag back to its start draws nothing: {events:?}");

    placing.set(None);
    fixture.press_at(at).release_at(at);
    let events: Vec<ArtboardEvent> = log.borrow_mut().drain(..).collect();
    assert!(matches!(events.as_slice(), [ArtboardEvent::HandOffClick { .. }]), "a click with no placing size hands over: {events:?}");

    // Along one axis, so the drag draws no board on its way.
    fixture.press_at(at).move_to(at + Vec2::new(60.0, 0.0));
    fixture.move_to(at).release_at(at);
    let events: Vec<ArtboardEvent> = log.borrow_mut().drain(..).collect();
    assert!(!events.iter().any(|event| matches!(event, ArtboardEvent::HandOffClick { .. })), "a drag back to its start is no click: {events:?}");

    // The same out-and-back inside one frame: the host would give a tool that takes only the last move the press point.
    fixture.press_at(at);
    fixture.fixture().frame(vec![pointer::moved(at + Vec2::new(60.0, 0.0)), pointer::moved(at)]);
    fixture.release_at(at);
    let events: Vec<ArtboardEvent> = log.borrow_mut().drain(..).collect();
    assert!(
        !events.iter().any(|event| matches!(event, ArtboardEvent::HandOffClick { .. })),
        "a drag back to its start within a frame is no click: {events:?}"
    );

    // Diagonally, so the drag draws a board on its way: the run it began is closed, not left open.
    fixture.press_at(at);
    fixture.fixture().frame(vec![pointer::moved(at + Vec2::new(60.0, 40.0)), pointer::moved(at)]);
    fixture.release_at(at);
    let events: Vec<ArtboardEvent> = log.borrow_mut().drain(..).collect();
    assert!(matches!(events.first(), Some(ArtboardEvent::Draw(EditEvent::Begin { .. }))), "the excursion began a board: {events:?}");
    assert!(matches!(events.last(), Some(ArtboardEvent::Draw(EditEvent::Cancel { .. }))), "the board is cancelled at the release: {events:?}");
    assert!(!events.iter().any(|event| matches!(event, ArtboardEvent::HandOffClick { .. })), "no click: {events:?}");

    // While placing, a drag back to its start places nothing either.
    placing.set(Some(size));
    fixture.press_at(at);
    fixture.fixture().frame(vec![pointer::moved(at + Vec2::new(60.0, 40.0)), pointer::moved(at)]);
    fixture.release_at(at);
    let events: Vec<ArtboardEvent> = log.borrow_mut().drain(..).collect();
    assert!(matches!(events.last(), Some(ArtboardEvent::Draw(EditEvent::Cancel { .. }))), "the board is cancelled: {events:?}");
    assert!(!events.iter().any(|event| matches!(event, ArtboardEvent::Place { .. })), "a drag back to its start places no board: {events:?}");
}

/// The host takes every move of a pasteboard press, so a press in the band at the canvas edge that only jitters inside
/// the click slop does not ask the app to scroll; a drag past the slop does.
#[trial]
fn a_click_near_the_canvas_edge_does_not_scroll_the_view() {
    use craft_ui::canvas::{Canvas, ToolHost, tool_pass};
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::runtime::access::Role;
    use craft_ui::testing::Fixture;

    let driven = Driven { tool: ArtboardTool::new(), placing: Rc::new(Cell::new(None)), log: Rc::new(RefCell::new(Vec::new())) };
    let tool = Rc::new(RefCell::new(driven));
    let scrolls = Rc::new(Cell::new(0_usize));
    let (hosted, seen) = (Rc::clone(&tool), Rc::clone(&scrolls));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        let mut reply = None;
        let _ = Canvas::new("Document").view(view).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *hosted.borrow_mut()));
            }
        });
        seen.set(seen.get() + usize::from(reply.unwrap_or_default().past_edge.is_some()));
    });
    fixture.settle();
    let canvas = fixture.by_role(Role::CANVAS)[0].rect;
    // Inside the edge band, off the corner.
    let at = egui::Pos2::new(canvas.right() - 8.0, canvas.center().y);
    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
    fixture.frame(vec![pointer::moved(at + Vec2::new(1.0, 0.0))]).frame(vec![pointer::moved(at)]);
    assert_eq!(scrolls.get(), 0, "a press that stays inside the click slop never scrolls");
    fixture.frame(vec![pointer::release(at)]).frame(Vec::new());

    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
    fixture.frame(vec![pointer::moved(at + Vec2::new(20.0, 0.0))]);
    assert!(scrolls.get() > 0, "a drag past the slop into the band scrolls");
    fixture.frame(vec![pointer::release(at + Vec2::new(20.0, 0.0))]).frame(Vec::new());
}

/// With Alt the press point is the centre of a drawn board, while it is dragged and once it is released; without Alt it
/// is a corner. Alt counts as it is held now, not as it was at the press (photocraft#33114).
#[trial]
fn alt_draws_a_board_from_its_centre() {
    let (mut fixture, _, log) = shown(None);
    let room = fixture.canvas();
    let press = Point::new((f64::from(room.rect.width()) / 2.0).round(), (f64::from(room.rect.height()) / 2.0).round());
    let by = Vec2::new(60.0, -40.0);
    let mut drawn = |at_press: egui::Modifiers, then: egui::Modifiers| {
        fixture.fixture().hold(at_press);
        fixture.press_at(room.center()).move_to(room.center() + by * 0.5);
        fixture.fixture().hold(then);
        fixture.move_to(room.center() + by).release_at(room.center() + by);
        let events: Vec<ArtboardEvent> = log.borrow_mut().drain(..).collect();
        match events.as_slice() {
            [.., ArtboardEvent::Draw(EditEvent::Update { value: shown, .. }), ArtboardEvent::Draw(EditEvent::Commit { after, .. })] => {
                assert_eq!(shown, after, "the release keeps the board the drag showed");
                *after
            }
            other => panic!("a drag must end in an Update and a Commit, got {other:?}"),
        }
    };
    let board = drawn(egui::Modifiers::NONE, egui::Modifiers::ALT);
    assert_eq!(board.center(), press);
    let plain = drawn(egui::Modifiers::ALT, egui::Modifiers::NONE);
    assert_eq!((plain.x0, plain.y1), (press.x, press.y));
    assert_eq!(board.size(), plain.size() * 2.0);
}

/// A pointer that moves on after the release, in the release's own pass, does not move the board the drag reports.
#[trial]
fn a_move_after_the_release_in_its_pass_draws_nothing() {
    let (mut fixture, _, log) = shown(None);
    let from = fixture.canvas().center();
    let to = from + Vec2::new(60.0, 40.0);
    fixture.press_at(from).move_to(to);
    fixture.fixture().frame(vec![pointer::release(to), pointer::moved(to + Vec2::new(50.0, 20.0))]);
    let events = log.borrow();
    match events.as_slice() {
        [.., ArtboardEvent::Draw(EditEvent::Update { value: shown, .. }), ArtboardEvent::Draw(EditEvent::Commit { after, .. })] => {
            assert_eq!(shown, after, "the last board of the drag is the committed one");
        }
        other => panic!("a drag must end in an Update and a Commit, got {other:?}"),
    }
}

/// Over the pasteboard the cursor is the crosshair with the tool's board icon, the hotspot on the crosshair's centre;
/// with the precise cursors (Caps Lock) the plain crosshair (photocraft#16823).
#[trial]
fn the_pasteboard_cursor_is_the_crosshair_with_the_board_icon_and_caps_lock_gives_the_crosshair() {
    use craft_behavior::{Cursor, PaintedCursor, PointerGlyph};
    use craft_ui::primitives::ToolIcon;
    let (mut fixture, _, _) = shown(None);
    let at = fixture.canvas().center();
    fixture.move_to(at);
    let ctx = fixture.fixture().ctx().clone();
    let board = Some(Cursor::Painted(PaintedCursor::pointer_tool(PointerGlyph::Crosshair, ToolIcon::Artboard.icon())));
    assert_eq!(craft_ui::runtime::cursor::current(&ctx), board, "the crosshair with the board icon");
    craft_ui::runtime::windows::WindowHost::of(&ctx).set_caps_lock(Some(true));
    fixture.move_to(at + Vec2::new(4.0, 0.0));
    assert_eq!(craft_ui::runtime::cursor::current(&ctx), Some(Cursor::Painted(PaintedCursor::Crosshair)), "Caps Lock: the crosshair");
}

/// Photoshop's rules over one board with content in its lower left: the tool and the overlay on one canvas, as the app
/// shows them, the overlay's id and every event either reported.
struct Overlay {
    fixture: ToolFixture<Driven>,
    id: Rc<Cell<Option<egui::Id>>>,
    log: Rc<RefCell<Vec<ArtboardEvent>>>,
    items: Rc<RefCell<Vec<craft_draw::ui::ArtboardItem>>>,
    /// The overlay takes presses on the labels alone, with the board selected.
    labels_only: Rc<Cell<bool>>,
}

const BOARD: craft_behavior::kurbo::Rect = craft_behavior::kurbo::Rect::new(100.0, 80.0, 300.0, 250.0);
const CONTENT: craft_behavior::kurbo::Rect = craft_behavior::kurbo::Rect::new(120.0, 180.0, 200.0, 240.0);

fn overlay() -> Overlay {
    use craft_draw::ui::ArtboardItem;
    use craft_draw::ui::artboard::ArtboardOverlay;
    use craft_ui::contract::Show as _;
    let mut item = ArtboardItem::new("Artboard 1", BOARD);
    item.content = vec![CONTENT];
    let items = Rc::new(RefCell::new(vec![item]));
    let (id, log) = (Rc::new(Cell::new(None)), Rc::new(RefCell::new(Vec::new())));
    let mut tool = ArtboardTool::new();
    tool.items(&items.borrow());
    let driven = Driven { tool, placing: Rc::new(Cell::new(None)), log: Rc::clone(&log) };
    let (id_seen, log_seen, items_seen) = (Rc::clone(&id), Rc::clone(&log), Rc::clone(&items));
    let labels_only = Rc::new(Cell::new(false));
    let labels_seen = Rc::clone(&labels_only);
    let mut fixture = ToolFixture::with_view(
        "Artboard",
        driven,
        |room| CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0),
        move |ui, body| {
            let items = items_seen.borrow();
            let output = if labels_seen.get() {
                ArtboardOverlay::new("Artboards", &items, &[0]).labels_only(craft_behavior::CursorIcon::Grab.into()).show_at(ui, body.rect)
            } else {
                ArtboardOverlay::new("Artboards", &items, &[]).show_at(ui, body.rect)
            };
            id_seen.set(Some(output.response.id));
            log_seen.borrow_mut().extend(output.events);
        },
    );
    fixture.forget();
    log.borrow_mut().clear();
    Overlay { fixture, id, log, items, labels_only }
}

impl Overlay {
    /// Where document point `at` shows: the view puts the room's half size at the canvas's centre.
    fn screen(&self, at: Point) -> egui::Pos2 {
        let room = self.fixture.canvas().rect;
        let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        view.to_screen(at)
    }

    /// Drags from `from` by `by` and returns what the tool and the overlay reported.
    fn drag(&mut self, from: egui::Pos2, by: Vec2) -> Vec<ArtboardEvent> {
        self.fixture.drag_from(from, by);
        self.log.borrow_mut().drain(..).collect()
    }
}

/// The offset a finished board move committed, if the events hold one.
fn moved_by(events: &[ArtboardEvent]) -> Option<craft_behavior::kurbo::Vec2> {
    events.iter().find_map(|event| match event {
        ArtboardEvent::Move { event: EditEvent::Commit { after, .. }, .. } => Some(*after),
        _ => None,
    })
}

/// Photoshop's rules: a press inside a board off its content reaches the tool, which hands it over (the press stays
/// open, so the tool the app makes current gets its drag) and moves nothing; a drag on the board's name label or on its
/// content moves the board; a drag on the pasteboard still draws (photocraft#19827).
#[trial]
fn a_board_moves_by_its_label_and_its_content_and_a_press_off_its_content_hands_over() {
    let mut rig = overlay();
    let by = Vec2::new(30.0, 20.0);

    let empty = Point::new(260.0, 120.0);
    let events = rig.drag(rig.screen(empty), by);
    assert!(
        events.iter().any(|event| matches!(event, ArtboardEvent::HandOff { index: 0, at, .. } if at.distance(empty) < 1.0)),
        "a press off the content hands over at the press: {events:?}"
    );
    assert!(moved_by(&events).is_none() && !events.iter().any(|e| matches!(e, ArtboardEvent::Select { .. } | ArtboardEvent::Draw(_))), "{events:?}");
    assert!(
        rig.fixture.gestures().contains(&craft_behavior::GesturePhase::Begin),
        "the handed-over press stays open as a gesture of the canvas's tool"
    );

    let label =
        rig.fixture.fixture().part_rect(rig.id.get().expect("the overlay's id"), craft_behavior::PartKey::new("label").at(0)).expect("a label area");
    let top_left = rig.screen(BOARD.origin());
    assert!(label.max.y <= top_left.y && label.min.x >= top_left.x - 1.0, "the label sits above the board's corner: {label:?}");
    let events = rig.drag(label.center(), by);
    assert!(moved_by(&events).is_some_and(|offset| offset.x > 0.0 && offset.y > 0.0), "a drag on the label moves the board: {events:?}");

    let events = rig.drag(rig.screen(CONTENT.center()), by);
    assert!(moved_by(&events).is_some_and(|offset| offset.x > 0.0 && offset.y > 0.0), "a drag on the content moves the board: {events:?}");
    assert!(!events.iter().any(|event| matches!(event, ArtboardEvent::HandOff { .. })), "{events:?}");

    let events = rig.drag(rig.screen(Point::new(20.0, 20.0)), by);
    assert!(events.iter().any(|event| matches!(event, ArtboardEvent::Draw(EditEvent::Commit { .. }))), "a drag on the pasteboard draws: {events:?}");
    assert!(!events.iter().any(|event| matches!(event, ArtboardEvent::HandOff { .. })), "{events:?}");
}

/// The second press of a double click on the name label is not the overlay's: it falls through to the `Pasteboard`'s
/// name beneath (its rename field), so only the first press selects the board.
#[trial]
fn a_double_press_on_the_label_leaves_its_second_press_to_the_pasteboard_name() {
    let mut rig = overlay();
    // On the name's text: the label's area reaches past it, and there is nothing to rename there.
    let name = rig.screen(BOARD.origin()) + Vec2::new(10.0, -10.0);
    rig.fixture.double_press_at(name);
    let events: Vec<ArtboardEvent> = rig.log.borrow_mut().drain(..).collect();
    let selects = events.iter().filter(|event| matches!(event, ArtboardEvent::Select { .. })).count();
    assert_eq!(selects, 1, "only the first press of the double click is the overlay's: {events:?}");
}

/// A drag on the label is no click: a second label drag right after it moves the board again instead of being taken
/// for the second press of a double click.
#[trial]
fn a_second_label_drag_right_after_the_first_moves_the_board_again() {
    let mut rig = overlay();
    let id = rig.id.get().expect("the overlay's id");
    let by = Vec2::new(30.0, 20.0);
    for _ in 0..2 {
        let label = rig.fixture.fixture().part_rect(id, craft_behavior::PartKey::new("label").at(0)).expect("a label area");
        rig.fixture.press_at(label.center()).move_to(label.center() + by).release_at(label.center() + by);
        let events: Vec<ArtboardEvent> = rig.log.borrow_mut().drain(..).collect();
        assert!(moved_by(&events).is_some(), "each label drag moves the board: {events:?}");
    }
}

/// A label drag whose label hides before the release (the board renamed to nothing, as zooming out hides it) still
/// ends: the release reaches the held label and commits the move.
#[trial]
fn a_label_drag_ends_when_the_label_hides_during_it() {
    let mut rig = overlay();
    let label =
        rig.fixture.fixture().part_rect(rig.id.get().expect("the overlay's id"), craft_behavior::PartKey::new("label").at(0)).expect("a label area");
    let by = Vec2::new(30.0, 20.0);
    rig.fixture.press_at(label.center()).move_to(label.center() + by * 0.5);
    rig.items.borrow_mut()[0].name.clear();
    rig.fixture.move_to(label.center() + by).release_at(label.center() + by);
    let events: Vec<ArtboardEvent> = rig.log.borrow_mut().drain(..).collect();
    assert!(moved_by(&events).is_some_and(|offset| offset.x > 0.0 && offset.y > 0.0), "the move commits on the release: {events:?}");
}

/// With the labels alone, as an app's move tool shows the overlay: the label shows the given cursor and a press on it
/// reports its board, also one already selected, and once the app then shows the whole overlay the same press goes on
/// as a drag of the board. A press on the board's content is not the overlay's (photocraft#25451).
#[trial]
fn with_labels_only_a_label_press_selects_and_goes_on_as_a_drag_of_the_whole_overlay() {
    let mut rig = overlay();
    rig.labels_only.set(true);
    let by = Vec2::new(30.0, 20.0);
    let taken = |events: &[ArtboardEvent]| events.iter().any(|e| matches!(e, ArtboardEvent::Select { .. } | ArtboardEvent::Move { .. }));

    let events = rig.drag(rig.screen(CONTENT.center()), by);
    assert!(!taken(&events), "the content is not the overlay's: {events:?}");
    assert!(rig.fixture.gestures().contains(&craft_behavior::GesturePhase::Begin), "the canvas's tool gets the press on the content");

    let id = rig.id.get().expect("the overlay's id");
    let label = rig.fixture.fixture().part_rect(id, craft_behavior::PartKey::new("label").at(0)).expect("a label area");
    rig.fixture.move_to(label.center());
    let ctx = rig.fixture.fixture().ctx().clone();
    assert_eq!(craft_ui::runtime::cursor::current(&ctx), Some(craft_behavior::CursorIcon::Grab.into()), "the label shows the app's cursor");

    rig.fixture.press_at(label.center());
    let events: Vec<ArtboardEvent> = rig.log.borrow_mut().drain(..).collect();
    assert!(matches!(events.as_slice(), [ArtboardEvent::Select { indices, .. }] if indices == &[0]), "the press selects: {events:?}");
    rig.labels_only.set(false);
    rig.fixture.move_to(label.center() + by).release_at(label.center() + by);
    let events: Vec<ArtboardEvent> = rig.log.borrow_mut().drain(..).collect();
    let dragged = craft_behavior::kurbo::Vec2::new(f64::from(by.x), f64::from(by.y));
    assert_eq!(moved_by(&events), Some(dragged), "the same press moves the board by the drag: {events:?}");
}

/// Drags from `from` through each step: an offset from `from` and whether Shift is down there. Releases at the last one
/// and returns the committed move.
fn drag_with_shift(rig: &mut Overlay, from: egui::Pos2, shift_at_press: bool, steps: &[(Vec2, bool)]) -> craft_behavior::kurbo::Vec2 {
    let mods = |shift| if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
    rig.fixture.fixture().hold(mods(shift_at_press));
    rig.fixture.press_at(from);
    for &(by, shift) in steps {
        rig.fixture.fixture().hold(mods(shift));
        rig.fixture.move_to(from + by);
    }
    rig.fixture.release_at(from + steps.last().expect("a step").0);
    rig.fixture.fixture().hold(egui::Modifiers::NONE);
    let events: Vec<ArtboardEvent> = rig.log.borrow_mut().drain(..).collect();
    moved_by(&events).unwrap_or_else(|| panic!("the drag commits a move: {events:?}"))
}

/// Shift pressed during a label drag keeps the board on the axis the pointer went further along, and releasing it frees
/// the move again. A Shift held since the press, and one during a drag of the content, leave the move free
/// (photocraft#25456).
#[trial]
fn shift_pressed_during_a_label_drag_keeps_the_board_on_one_axis() {
    let mut rig = overlay();
    let id = rig.id.get().expect("the overlay's id");
    let label = rig.fixture.fixture().part_rect(id, craft_behavior::PartKey::new("label").at(0)).expect("a label area").center();
    let (wide, tall) = (Vec2::new(60.0, 15.0), Vec2::new(15.0, 60.0));
    let offset = craft_behavior::kurbo::Vec2::new;

    let by = drag_with_shift(&mut rig, label, false, &[(wide * 0.5, false), (wide, true)]);
    assert_eq!(by, offset(60.0, 0.0), "a mostly horizontal drag stays on the horizontal axis");
    let by = drag_with_shift(&mut rig, label, false, &[(tall * 0.5, false), (tall, true)]);
    assert_eq!(by, offset(0.0, 60.0), "a mostly vertical drag stays on the vertical axis");
    let by = drag_with_shift(&mut rig, label, false, &[(wide * 0.5, true), (wide, true)]);
    assert_eq!(by, offset(60.0, 0.0), "a Shift pressed before the first move locks too");
    let by = drag_with_shift(&mut rig, label, true, &[(Vec2::ZERO, false), (wide * 0.5, true), (wide, true)]);
    assert_eq!(by, offset(60.0, 0.0), "a Shift held at the press locks once it was released and pressed again");

    let free = offset(60.0, 15.0);
    let by = drag_with_shift(&mut rig, label, false, &[(wide * 0.5, false), (wide, true), (wide, false)]);
    assert_eq!(by, free, "the move is free again without Shift");
    let by = drag_with_shift(&mut rig, label, true, &[(wide * 0.5, true), (wide, true)]);
    assert_eq!(by, free, "a Shift held since the press does not lock");
    let content = rig.screen(CONTENT.center());
    let by = drag_with_shift(&mut rig, content, false, &[(wide * 0.5, false), (wide, true)]);
    assert_eq!(by, free, "a drag of the content is not the label's");
}

/// Shift while drawing makes the board a square of the drag's shorter side, from the press towards the pointer, also
/// from a press between pixels. Pressed or released while the pointer rests, it changes the board at once
/// (photocraft#33115).
#[trial]
fn shift_draws_a_square_board_of_the_shorter_side() {
    let (mut fixture, _, log) = shown(None);
    let from = fixture.canvas().center() + Vec2::new(0.4, 0.0);
    let to = from + Vec2::new(-60.3, 40.7);
    let last = || match log.borrow().last() {
        Some(ArtboardEvent::Draw(EditEvent::Update { value, .. })) => *value,
        other => panic!("the drag draws a board, got {other:?}"),
    };
    fixture.press_at(from).move_to(to);
    let free = last();
    assert!(free.width() > free.height(), "without Shift the board follows the pointer: {free:?}");

    fixture.fixture().hold(egui::Modifiers::SHIFT).frame(Vec::new());
    let square = last();
    assert_eq!(square.width(), square.height(), "{square:?}");
    assert_eq!((square.x1, square.y0, square.y1), (free.x1, free.y0, free.y1), "the shorter side, from the press");
    fixture.fixture().hold(egui::Modifiers::NONE).frame(Vec::new());
    assert_eq!(last(), free, "Shift released at rest frees the board again");

    fixture.fixture().hold(egui::Modifiers::SHIFT);
    fixture.release_at(to);
    let events = log.borrow();
    assert!(matches!(events.last(), Some(ArtboardEvent::Draw(EditEvent::Commit { after, .. })) if *after == square), "{events:?}");
}
